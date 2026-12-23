//! Straightening a tilted scan before it is read.
//!
//! A sheet fed into a scanner at a slant gives a page image whose lines of text run a few degrees
//! off horizontal. The recognition models read such lines worse the steeper they are (a test
//! page read cleanly at 4°, lost letters at 7° and most words at 15°), and the boxes they give
//! are upright, so the invisible text would not follow the words. [`Deskew::detect`] finds the
//! tilt of the lines, [`Deskew::straighten`] turns a copy of the image level for reading, and
//! [`Deskew::to_source`] maps a point of the straightened copy back onto the page image, so the
//! text layer lies along the tilted words. The page image itself is not changed.
//!
//! The tilt is found from the projection profile (the classic method of Postl, 1986): the ink is
//! counted row by row as if the image were turned by each candidate angle, and the angle at which
//! the rows change most sharply from line to gap is the one that lines the text up.

#![deny(clippy::indexing_slicing)]

/// The steepest tilt looked for, either way, in degrees.
pub const MAX_DEGREES: f32 = 15.0;
/// A tilt smaller than this is left alone: the lines read well, and turning the image only blurs
/// it.
pub const MIN_DEGREES: f32 = 0.5;
/// The image is looked at in square cells, so that its longer side has at most this many.
pub(crate) const CELLS: u32 = 1000;
/// At most this many ink cells are counted (a dense page is sampled evenly).
const MAX_POINTS: usize = 200_000;
/// Fewer ink cells than this is not enough text to judge a tilt by.
const MIN_POINTS: usize = 64;
/// The best angle's score must beat the average over all the angles tried by this factor: a
/// photograph or a page of shapes scores about the same at every angle and is left alone (a disc
/// varies by under 10%; eight lines of text peak at about 15 times the average).
pub(crate) const MIN_CONTRAST: f64 = 3.0;
/// The straightened copy may hold at most this many pixels.
pub(crate) const MAX_PIXELS: u64 = 1 << 28;

/// A tilt found in an image, and the straightened copy's geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deskew {
    degrees: f32,
    cos: f64,
    sin: f64,
    source: (u32, u32),
    size: (u32, u32),
}

/// The number of 8-bit channels of an image `width` × `height` held in `len` bytes: grey, RGB or
/// RGBA.
pub(crate) fn channels(len: usize, width: u32, height: u32) -> Option<usize> {
    let n = (width as usize).checked_mul(height as usize)?;
    if n == 0 {
        return None;
    }
    [1, 3, 4].into_iter().find(|c| n.checked_mul(*c) == Some(len))
}

/// The brightness of the pixel starting at `px` (Rec. 601 weights).
pub(crate) fn luma(px: &[u8]) -> u8 {
    match px {
        [r, g, b, ..] => ((*r as u32 * 299 + *g as u32 * 587 + *b as u32 * 114) / 1000) as u8,
        [v, ..] => *v,
        [] => 255,
    }
}

/// Otsu's threshold of a brightness histogram: the level that best splits it into ink and paper.
pub(crate) fn otsu(hist: &[u64; 256]) -> u8 {
    let total: u64 = hist.iter().sum();
    let sum: f64 = hist.iter().enumerate().map(|(i, n)| i as f64 * *n as f64).sum();
    let (mut below, mut below_sum, mut best, mut level) = (0u64, 0.0f64, -1.0f64, 0u8);
    for (i, n) in hist.iter().enumerate() {
        below += n;
        below_sum += i as f64 * *n as f64;
        let above = total - below;
        if below == 0 || above == 0 {
            continue;
        }
        let (m0, m1) = (below_sum / below as f64, (sum - below_sum) / above as f64);
        let between = below as f64 * above as f64 * (m0 - m1) * (m0 - m1);
        if between > best {
            best = between;
            level = i as u8;
        }
    }
    level
}

/// The ink of an image looked at in square cells, so that its longer side has at most `cells`
/// of them: the inked cells' positions relative to its centre (in cells), and the cell side in
/// pixels.
pub(crate) fn ink(pixels: &[u8], width: u32, height: u32, cells: u32) -> Option<(Vec<[f32; 2]>, u32)> {
    let ch = channels(pixels.len(), width, height)?;
    let cell = width.max(height).div_ceil(cells.max(1)).max(1);
    let (cw, chh) = (width.div_ceil(cell), height.div_ceil(cell));
    // The darkest pixel of each cell, so a thin stroke is not lost between samples.
    let mut dark = vec![255u8; (cw as usize).checked_mul(chh as usize)?];
    for (i, px) in pixels.chunks_exact(ch).enumerate() {
        let (x, y) = ((i % width as usize) as u32, (i / width as usize) as u32);
        let at = (y / cell) as usize * cw as usize + (x / cell) as usize;
        if let Some(d) = dark.get_mut(at) {
            *d = (*d).min(luma(px));
        }
    }
    let mut hist = [0u64; 256];
    for d in &dark {
        if let Some(h) = hist.get_mut(*d as usize) {
            *h += 1;
        }
    }
    let (lo, hi) = (hist.iter().position(|n| *n > 0)?, hist.iter().rposition(|n| *n > 0)?);
    // A blank or nearly uniform page has no ink to speak of.
    if hi.saturating_sub(lo) < 64 {
        return None;
    }
    let level = otsu(&hist);
    let count = dark.iter().filter(|d| **d <= level).count();
    // More ink than paper: a dark picture, not text on a page.
    if count < MIN_POINTS || count > dark.len() / 2 {
        return None;
    }
    let step = count.div_ceil(MAX_POINTS).max(1);
    let (mx, my) = (cw as f32 / 2.0, chh as f32 / 2.0);
    let points = dark
        .iter()
        .enumerate()
        .filter(|(_, d)| **d <= level)
        .step_by(step)
        .map(|(i, _)| [(i % cw as usize) as f32 + 0.5 - mx, (i / cw as usize) as f32 + 0.5 - my])
        .collect();
    Some((points, cell))
}

/// The projection profile of the ink turned level by `degrees`: how much ink falls in each row of
/// `rows` (which it clears first).
pub(crate) fn profile(points: &[[f32; 2]], degrees: f64, rows: &mut [f64]) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    rows.iter_mut().for_each(|r| *r = 0.0);
    let half = (rows.len() / 2) as f64;
    for [x, y] in points {
        // The row of this point in the copy turned level (see `Deskew::to_source`), shared
        // between the two rows it falls between: counted whole, the grid of cells would line up
        // with the rows at some angles and make a picture look like lines.
        let row = -sin * *x as f64 + cos * *y as f64 + half;
        let (i, t) = (row.floor(), row - row.floor());
        if i >= 0.0 {
            let i = i as usize;
            if let Some(r) = rows.get_mut(i) {
                *r += 1.0 - t;
            }
            if let Some(r) = rows.get_mut(i + 1) {
                *r += t;
            }
        }
    }
}

/// How sharply the ink's rows change when the image is turned level by `degrees`: the sum of the
/// squared differences between neighbouring rows of the projection profile.
pub(crate) fn score(points: &[[f32; 2]], degrees: f64, rows: &mut [f64]) -> f64 {
    profile(points, degrees, rows);
    rows.windows(2).map(|w| if let [a, b] = w { (a - b).powi(2) } else { 0.0 }).sum()
}

/// The rows a profile of an image `width` × `height` needs: every row a turned point can fall
/// in (the cell grid's diagonal), and a margin.
pub(crate) fn profile_rows(width: u32, height: u32) -> Vec<f64> {
    let side = width.max(height).div_ceil(width.max(height).div_ceil(CELLS).max(1)) as usize;
    vec![0f64; side.saturating_mul(3).saturating_add(4)]
}

/// The coarse search: each half degree within [`MAX_DEGREES`] either way, and its score.
pub(crate) fn coarse_scores(points: &[[f32; 2]], rows: &mut [f64]) -> Vec<(f64, f64)> {
    let steps = (MAX_DEGREES * 2.0) as i32;
    (-steps..=steps)
        .map(|i| {
            let d = i as f64 * 0.5;
            (d, score(points, d, rows))
        })
        .collect()
}

/// The best angle and its score, after the fine search (every twentieth of a degree) around the
/// best of `coarse`.
pub(crate) fn refine(points: &[[f32; 2]], coarse: &[(f64, f64)], rows: &mut [f64]) -> (f64, f64) {
    let (mut best, mut best_score) = coarse.iter().copied().fold((0.0, f64::MIN), |b, c| if c.1 > b.1 { c } else { b });
    let centre = best;
    for i in -10..=10 {
        let d = centre + i as f64 * 0.05;
        let s = score(points, d, rows);
        if s > best_score {
            (best, best_score) = (d, s);
        }
    }
    (best, best_score)
}

/// The mean of the scores in `coarse`.
pub(crate) fn mean(coarse: &[(f64, f64)]) -> f64 {
    coarse.iter().map(|c| c.1).sum::<f64>() / coarse.len().max(1) as f64
}

impl Deskew {
    /// The tilt of the lines of text in an image (grey, RGB or RGBA bytes, `width` × `height`
    /// pixels), if there is one between [`MIN_DEGREES`] and [`MAX_DEGREES`] and the image looks
    /// like text. `None` for a level page, a blank one, a picture, or bytes of the wrong length.
    pub fn detect(pixels: &[u8], width: u32, height: u32) -> Option<Deskew> {
        let (points, _) = ink(pixels, width, height, CELLS)?;
        let mut rows = profile_rows(width, height);
        let coarse = coarse_scores(&points, &mut rows);
        let mean = mean(&coarse);
        let best_coarse = coarse.iter().map(|c| c.1).fold(f64::MIN, f64::max);
        if !(mean > 0.0 && best_coarse >= mean * MIN_CONTRAST) {
            return None;
        }
        let (best, _) = refine(&points, &coarse, &mut rows);
        let degrees = best as f32;
        if degrees.abs() < MIN_DEGREES || degrees.abs() > MAX_DEGREES + 0.5 {
            return None;
        }
        Deskew::new(degrees, width, height)
    }

    /// The straightening of a `width` × `height` image whose lines tilt by `degrees` (positive:
    /// they run down to the right, as the image is shown, y down). `None` for an empty image, an
    /// angle that is not finite or steeper than 45°, or a copy too large to hold.
    pub fn new(degrees: f32, width: u32, height: u32) -> Option<Deskew> {
        if !degrees.is_finite() || degrees.abs() > 45.0 || width == 0 || height == 0 {
            return None;
        }
        let (sin, cos) = (degrees as f64).to_radians().sin_cos();
        let (w, h) = (width as f64, height as f64);
        let size = ((w * cos.abs() + h * sin.abs()).ceil(), (w * sin.abs() + h * cos.abs()).ceil());
        if !(size.0 >= 1.0 && size.1 >= 1.0 && size.0 * size.1 <= MAX_PIXELS as f64) {
            return None;
        }
        Some(Deskew { degrees, cos, sin, source: (width, height), size: (size.0 as u32, size.1 as u32) })
    }

    /// The tilt, in degrees (positive: the lines run down to the right).
    pub fn degrees(&self) -> f32 {
        self.degrees
    }

    /// The straightened copy's width and height, in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Where a point of the straightened copy (pixels, y down) lies in the source image.
    pub fn to_source(&self, x: f32, y: f32) -> [f32; 2] {
        let (dx, dy) = (x as f64 - self.size.0 as f64 / 2.0, y as f64 - self.size.1 as f64 / 2.0);
        let sx = self.cos * dx - self.sin * dy + self.source.0 as f64 / 2.0;
        let sy = self.sin * dx + self.cos * dy + self.source.1 as f64 / 2.0;
        [sx as f32, sy as f32]
    }

    /// The straightened copy of `pixels` (the image this was made for: grey, RGB or RGBA), as
    /// grey bytes of [`Deskew::size`], white where the turned image leaves corners empty. `None`
    /// if the bytes do not fit the image's size.
    pub fn straighten(&self, pixels: &[u8]) -> Option<Vec<u8>> {
        let (w, h) = self.source;
        let ch = channels(pixels.len(), w, h)?;
        let grey: Vec<u8> = if ch == 1 { pixels.to_vec() } else { pixels.chunks_exact(ch).map(luma).collect() };
        let at = |x: i64, y: i64| -> f64 {
            if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                return 255.0;
            }
            grey.get(y as usize * w as usize + x as usize).map_or(255.0, |v| *v as f64)
        };
        let (out_w, out_h) = self.size;
        let mut out = Vec::with_capacity((out_w as usize).checked_mul(out_h as usize)?);
        for y in 0..out_h {
            for x in 0..out_w {
                // Bilinear: the four source pixels around the point, by their pixel centres.
                let [sx, sy] = self.to_source(x as f32 + 0.5, y as f32 + 0.5);
                let (fx, fy) = (sx as f64 - 0.5, sy as f64 - 0.5);
                let (x0, y0) = (fx.floor(), fy.floor());
                let (tx, ty) = (fx - x0, fy - y0);
                let (x0, y0) = (x0 as i64, y0 as i64);
                let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx;
                let bottom = at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx;
                out.push((top * (1.0 - ty) + bottom * ty).round().clamp(0.0, 255.0) as u8);
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey page `w` × `h` with `lines` rows of word-like dashes, drawn tilted by `degrees`
    /// (positive: down to the right). Recognition of real tilted text is tested in the engine
    /// (`recognize_text_straightens_a_tilted_scan`).
    fn tilted_page(w: u32, h: u32, lines: u32, degrees: f64) -> Vec<u8> {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        let mut px = vec![250u8; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                // Turn the page point back level and ask whether the level layout has ink there.
                let (dx, dy) = (x as f64 - cx, y as f64 - cy);
                let (lx, ly) = (cos * dx + sin * dy + cx, -sin * dx + cos * dy + cy);
                let line = ((ly - 60.0) / 40.0).floor();
                let in_line = (0.0..lines as f64).contains(&line) && (ly - 60.0 - line * 40.0) < 14.0;
                // Words of 50 px with 12 px gaps, strokes every 6 px, inside the margins.
                let in_word = lx > 40.0 && lx < w as f64 - 40.0 && (lx - 40.0) % 62.0 < 50.0 && (lx as i64 % 6) < 3;
                if in_line && in_word {
                    px[(y * w + x) as usize] = 20;
                }
            }
        }
        px
    }

    #[test]
    fn finds_the_tilt_of_lines_of_text() {
        for degrees in [-12.0, -7.0, -3.0, 1.5, 4.0, 9.0, 14.0] {
            let page = tilted_page(600, 500, 8, degrees);
            let found = Deskew::detect(&page, 600, 500).unwrap_or_else(|| panic!("{degrees}°: no tilt found"));
            assert!((found.degrees() as f64 - degrees).abs() <= 0.15, "{degrees}°: found {}", found.degrees());
        }
    }

    #[test]
    fn a_level_page_is_left_alone() {
        assert_eq!(Deskew::detect(&tilted_page(600, 500, 8, 0.0), 600, 500), None);
        assert_eq!(Deskew::detect(&tilted_page(600, 500, 8, 0.3), 600, 500), None);
    }

    #[test]
    fn blank_pages_pictures_and_bad_sizes_are_left_alone() {
        assert_eq!(Deskew::detect(&vec![255u8; 400 * 300], 400, 300), None, "blank");
        assert_eq!(Deskew::detect(&vec![0u8; 400 * 300], 400, 300), None, "black");
        // A filled disc: the same at every angle.
        let disc: Vec<u8> = (0..400 * 300).map(|i| if ((i % 400) as f64 - 200.0).hypot((i / 400) as f64 - 150.0) < 80.0 { 0 } else { 255 }).collect();
        assert_eq!(Deskew::detect(&disc, 400, 300), None, "disc");
        // Bytes that fit no channel count, and empty images.
        assert_eq!(Deskew::detect(&[0u8; 7], 2, 2), None);
        assert_eq!(Deskew::detect(&[], 0, 0), None);
        assert_eq!(Deskew::detect(&[0u8; 4], 0, 4), None);
        for bad in [f32::NAN, f32::INFINITY, 46.0, -90.0] {
            assert_eq!(Deskew::new(bad, 10, 10), None, "{bad}");
        }
        assert_eq!(Deskew::new(5.0, 0, 10), None);
        assert_eq!(Deskew::new(5.0, u32::MAX, u32::MAX), None, "too large to hold");
    }

    #[test]
    fn rgb_and_rgba_images_are_read_like_grey() {
        let grey = tilted_page(600, 500, 8, 6.0);
        let rgb: Vec<u8> = grey.iter().flat_map(|v| [*v, *v, *v]).collect();
        let rgba: Vec<u8> = grey.iter().flat_map(|v| [*v, *v, *v, 255]).collect();
        let want = Deskew::detect(&grey, 600, 500);
        assert!(want.is_some());
        assert_eq!(Deskew::detect(&rgb, 600, 500), want);
        assert_eq!(Deskew::detect(&rgba, 600, 500), want);
    }

    /// Straightening a tilted page gives the level layout again, and `to_source` takes each
    /// point of the copy back to the same ink on the page.
    #[test]
    fn the_straightened_copy_is_level_and_maps_back_onto_the_page() {
        let (w, h) = (600u32, 500u32);
        let page = tilted_page(w, h, 8, 8.0);
        let d = Deskew::detect(&page, w, h).unwrap();
        let straight = d.straighten(&page).unwrap();
        let (sw, sh) = d.size();
        assert_eq!(straight.len(), (sw * sh) as usize);
        assert!(sw > w && sh > h, "the copy holds the whole turned page: {sw} × {sh}");
        // Nothing is left to straighten.
        assert_eq!(Deskew::detect(&straight, sw, sh), None);
        // The copy's empty corners are paper.
        assert_eq!(straight[0], 255);
        // Every dark pixel of the copy maps back onto ink of the page.
        let mut checked = 0;
        for y in 0..sh {
            for x in 0..sw {
                if straight[(y * sw + x) as usize] > 60 {
                    continue;
                }
                let [px, py] = d.to_source(x as f32 + 0.5, y as f32 + 0.5);
                let near_ink = (-1..=1).any(|oy| {
                    (-1..=1).any(|ox| {
                        let (qx, qy) = (px as i64 + ox, py as i64 + oy);
                        qx >= 0 && qy >= 0 && (qx as u32) < w && (qy as u32) < h && page[(qy as u32 * w + qx as u32) as usize] < 128
                    })
                });
                assert!(near_ink, "copy ({x}, {y}) → page ({px}, {py})");
                checked += 1;
            }
        }
        assert!(checked > 1000, "{checked}");
        // The centres line up.
        let [cx, cy] = d.to_source(sw as f32 / 2.0, sh as f32 / 2.0);
        assert!((cx - w as f32 / 2.0).abs() < 1e-3 && (cy - h as f32 / 2.0).abs() < 1e-3);
        // Bytes of another image are refused.
        assert_eq!(d.straighten(&page[1..]), None);
    }
}
