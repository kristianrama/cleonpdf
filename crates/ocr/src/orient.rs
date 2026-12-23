//! Turning a page scanned sideways or upside down upright before it is read.
//!
//! A sheet fed into a scanner the wrong way round gives a page image whose text runs up or down
//! the page, or stands on its head. The recognition models read only upright text, so such a page
//! read as nothing or as noise. [`Turn::detect`] finds how the text is turned, in quarter turns,
//! [`Turn::upright`] makes an upright copy for reading, and [`Turn::to_source`] maps a point of
//! the copy back onto the page image, so the text layer lies along the turned words. The page
//! image itself is not changed.
//!
//! Sideways is told from upright by the projection profile ([`crate::deskew`]): across lines of
//! text there are empty rows between the lines, and along them hardly an empty column, since the
//! gaps between words do not line up from line to line. Upside down is told from upright by the letters: in
//! the Latin alphabet many more letters reach above the x-height (capitals, b d f h k l t, the dots
//! of i and j) than below the baseline (g j p q y), so the ink of each line leans to its top.

#![deny(clippy::indexing_slicing)]

use crate::deskew::{CELLS, MAX_PIXELS, MIN_CONTRAST, channels, coarse_scores, ink, luma, mean, profile, profile_rows, refine, score};

/// Sideways text is assumed only when the turned profile has this many times the empty rows of
/// the upright one, and at least [`MIN_GAPS`] of its rows empty (a scanned letter leaves an eighth
/// to a fifth of its rows empty between the lines, and about one column in fifty).
const SIDEWAYS: f64 = 2.0;
/// The least share of empty rows that counts as lines of text turned sideways.
const MIN_GAPS: f64 = 0.1;
/// A line's ink above its x-height must outweigh the ink below its baseline (or the reverse) by
/// this factor to tell which way up it is: a scanned letter has about twice as much or more, and
/// pangrams, unusually full of g, j, p, q and y, only a little more (they are left alone).
const UPRIGHT: f64 = 1.5;
/// The ink above and below the x-height together must be at least this share of all the ink: a
/// page of capitals or digits has none and cannot be told upside down.
const MIN_EXTENDERS: f64 = 0.03;
/// A row with less ink than this share of the fullest row is a gap between lines.
const GAP: f64 = 0.02;
/// The x-height band of a line: its rows with at least this share of the line's fullest row.
const BAND: f64 = 0.4;
/// A line must be at least this many rows (cells) tall to be weighed.
const MIN_LINE_ROWS: usize = 4;
/// At most this many rows are held for the letters' profile.
const MAX_ROWS: usize = 1 << 20;

/// How the text of an image is turned, in clockwise quarter turns (1: its tops point right, 2:
/// upside down, 3: its tops point left), and the upright copy's geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turn {
    quarters: u8,
    source: (u32, u32),
}

/// The ink points as they lie in the upright copy of a [`Turn`] of `quarters` (positions relative
/// to the centre, so only the axes change).
fn in_copy(points: &[[f32; 2]], quarters: u8) -> Vec<[f32; 2]> {
    points
        .iter()
        .map(|&[x, y]| match quarters % 4 {
            1 => [y, -x],
            2 => [-x, -y],
            3 => [-y, x],
            _ => [x, y],
        })
        .collect()
}

/// The ink above the x-height and below the baseline of each line of a projection profile.
fn line_extenders(rows: &[f64]) -> (f64, f64) {
    let max = rows.iter().copied().fold(0.0, f64::max);
    if max <= 0.0 {
        return (0.0, 0.0);
    }
    let (mut above, mut below) = (0.0, 0.0);
    for line in rows.split(|r| *r <= max * GAP).filter(|l| l.len() >= MIN_LINE_ROWS) {
        let peak = line.iter().copied().fold(0.0, f64::max);
        let in_band = |r: &f64| *r >= peak * BAND;
        let (Some(top), Some(bottom)) = (line.iter().position(in_band), line.iter().rposition(in_band)) else { continue };
        above += line.get(..top).map_or(0.0, |s| s.iter().sum());
        below += line.get(bottom + 1..).map_or(0.0, |s| s.iter().sum());
    }
    (above, below)
}

/// All the ink, and the ink above the x-height and below the baseline of the lines, of `points`
/// turned level by about `degrees`: the angle is first found again to a fiftieth of a degree, as a
/// line's x-height band is only a few rows tall at this resolution.
fn extenders(points: &[[f32; 2]], degrees: f64) -> (f64, f64, f64) {
    let reach = points.iter().map(|[x, y]| x.abs().max(y.abs())).fold(0.0f32, f32::max) as f64 * std::f64::consts::SQRT_2;
    // Every row a turned point can fall in, and a margin.
    let len = ((reach * 2.0).ceil() as usize).saturating_add(4);
    if len > MAX_ROWS {
        return (0.0, 0.0, 0.0);
    }
    let mut rows = vec![0f64; len];
    let (mut best, mut best_score) = (degrees, f64::MIN);
    for i in -15..=15 {
        let d = degrees + f64::from(i) * 0.02;
        let s = score(points, d, &mut rows);
        if s > best_score {
            (best, best_score) = (d, s);
        }
    }
    profile(points, best, &mut rows);
    let (above, below) = line_extenders(&rows);
    (rows.iter().sum(), above, below)
}

/// The share of the rows of a profile, between its first and last inked row, that are empty: the
/// gaps between lines.
fn gaps(rows: &[f64]) -> f64 {
    let max = rows.iter().copied().fold(0.0, f64::max);
    let (Some(first), Some(last)) = (rows.iter().position(|r| *r > max * GAP), rows.iter().rposition(|r| *r > max * GAP)) else {
        return 0.0;
    };
    let inked = rows.get(first..=last).unwrap_or_default();
    inked.iter().filter(|r| **r <= max * GAP).count() as f64 / inked.len().max(1) as f64
}

impl Turn {
    /// How the text of an image (grey, RGB or RGBA bytes, `width` × `height` pixels) is turned,
    /// if it is not upright and it can be told. `None` for an upright page, a blank one, a
    /// picture, a page whose way up cannot be told (all capitals, say), or bytes of the wrong
    /// length. Text slanted up to [`crate::deskew::MAX_DEGREES`] is recognised as well.
    pub fn detect(pixels: &[u8], width: u32, height: u32) -> Option<Turn> {
        let (points, _) = ink(pixels, width, height, CELLS)?;
        let mut rows = profile_rows(width, height);
        // With the lines across the image and with them along it: the best angle, its score, the
        // average score and the gaps between the lines.
        let mut best = |quarters: u8| {
            let turned = in_copy(&points, quarters);
            let coarse = coarse_scores(&turned, &mut rows);
            let (angle, score) = refine(&turned, &coarse, &mut rows);
            profile(&turned, angle, &mut rows);
            (quarters, angle, score, mean(&coarse), gaps(&rows))
        };
        let (across, along) = (best(0), best(1));
        let (quarters, angle, score, average, _) = if along.4 >= MIN_GAPS && along.4 >= across.4 * SIDEWAYS { along } else { across };
        if !(average > 0.0 && score >= average * MIN_CONTRAST) {
            return None;
        }
        // The letters are weighed at twice the resolution, so a line's x-height band is sharp.
        let (fine, _) = ink(pixels, width, height, CELLS.saturating_mul(2))?;
        let (total, above, below) = extenders(&in_copy(&fine, quarters), angle);
        if !(total > 0.0 && (above + below) >= total * MIN_EXTENDERS) {
            return None;
        }
        let quarters = if below >= above * UPRIGHT {
            quarters + 2
        } else if above >= below * UPRIGHT {
            quarters
        } else {
            return None;
        };
        Turn::new(quarters, width, height)
    }

    /// The turn of a `width` × `height` image whose text is turned by `quarters` clockwise quarter
    /// turns. `None` for upright (0, or a multiple of 4), an empty image, or a copy too large to
    /// hold.
    pub fn new(quarters: u8, width: u32, height: u32) -> Option<Turn> {
        let quarters = quarters % 4;
        if quarters == 0 || width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
            return None;
        }
        Some(Turn { quarters, source: (width, height) })
    }

    /// How far the text is turned, clockwise in degrees: 90, 180 or 270.
    pub fn degrees(&self) -> u16 {
        u16::from(self.quarters) * 90
    }

    /// The upright copy's width and height, in pixels.
    pub fn size(&self) -> (u32, u32) {
        let (w, h) = self.source;
        if self.quarters == 2 { (w, h) } else { (h, w) }
    }

    /// Where a point of the upright copy (pixels, y down) lies in the source image.
    pub fn to_source(&self, x: f32, y: f32) -> [f32; 2] {
        let (w, h) = (self.source.0 as f32, self.source.1 as f32);
        match self.quarters {
            1 => [w - y, x],
            2 => [w - x, h - y],
            3 => [y, h - x],
            _ => [x, y],
        }
    }

    /// The upright copy of `pixels` (the image this was made for: grey, RGB or RGBA), as grey
    /// bytes of [`Turn::size`]. `None` if the bytes do not fit the image's size.
    pub fn upright(&self, pixels: &[u8]) -> Option<Vec<u8>> {
        let (w, h) = self.source;
        let ch = channels(pixels.len(), w, h)?;
        let (out_w, out_h) = self.size();
        let mut out = Vec::with_capacity((out_w as usize).checked_mul(out_h as usize)?);
        for y in 0..out_h {
            for x in 0..out_w {
                // A quarter turn moves whole pixels: the source pixel under this one's centre.
                let [sx, sy] = self.to_source(x as f32 + 0.5, y as f32 + 0.5);
                // `new` refuses an empty image, so `w` and `h` are at least 1.
                let (sx, sy) = ((sx.floor() as usize).min(w.saturating_sub(1) as usize), (sy.floor() as usize).min(h.saturating_sub(1) as usize));
                let at = (sy * w as usize + sx) * ch;
                out.push(pixels.get(at..at + ch).map_or(255, luma));
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey image `w` × `h` turned by `quarters` clockwise, the way a scanner would give a page
    /// fed that way round.
    fn turn(px: &[u8], w: u32, h: u32, quarters: u8) -> (Vec<u8>, u32, u32) {
        let (mut out, mut w, mut h) = (px.to_vec(), w, h);
        for _ in 0..quarters % 4 {
            // One clockwise quarter turn: (x, y) → (h - 1 - y, x), size h × w.
            let mut next = vec![0u8; out.len()];
            for y in 0..h {
                for x in 0..w {
                    let (nx, ny) = (h - 1 - y, x);
                    next[(ny * h + nx) as usize] = out[(y * w + x) as usize];
                }
            }
            (out, w, h) = (next, h, w);
        }
        (out, w, h)
    }

    /// A grey page of lines of word-like marks that have the shape of Latin lowercase text: an
    /// x-height band, ascenders on every third letter and descenders on every eighth.
    fn lettered_page(w: u32, h: u32, lines: u32) -> Vec<u8> {
        let mut px = vec![250u8; (w * h) as usize];
        for line in 0..lines {
            let base = 60 + line * 44 + 24; // the baseline
            // Letters of uneven widths, so the lines' strokes do not line up in columns.
            let mut x = 40 + line * 7 % 11;
            let mut letter = 0u32;
            while x + 8 < w - 40 {
                if letter % 6 == 5 {
                    x += 8; // a space between words
                    letter += 1;
                    continue;
                }
                let top = if letter.is_multiple_of(3) { base - 22 } else { base - 12 };
                let bottom = if letter % 8 == 3 { base + 7 } else { base };
                for y in top..bottom {
                    for dx in 0..2 {
                        px[(y * w + x + dx) as usize] = 20;
                    }
                }
                // The letter's bars at the x-height and the baseline.
                let width = 6 + (letter * 7 + line * 3) % 5;
                for dx in 0..width {
                    px[((base - 12) * w + x + dx) as usize] = 20;
                    px[((base - 1) * w + x + dx) as usize] = 20;
                }
                x += width + 3;
                letter += 1;
            }
        }
        px
    }

    #[test]
    fn finds_how_the_text_is_turned() {
        let (w, h) = (600u32, 500u32);
        let page = lettered_page(w, h, 8);
        assert_eq!(Turn::detect(&page, w, h), None, "upright");
        for quarters in 1..=3 {
            let (turned, tw, th) = turn(&page, w, h, quarters);
            let found = Turn::detect(&turned, tw, th).unwrap_or_else(|| panic!("{quarters}: not found"));
            assert_eq!(found.degrees(), u16::from(quarters) * 90);
            // The upright copy is the page again, pixel for pixel.
            assert_eq!(found.size(), (w, h));
            assert_eq!(found.upright(&turned).unwrap(), page, "{quarters}");
        }
    }

    #[test]
    fn rgb_and_rgba_images_are_read_like_grey() {
        let (turned, w, h) = turn(&lettered_page(600, 500, 8), 600, 500, 3);
        let rgb: Vec<u8> = turned.iter().flat_map(|v| [*v, *v, *v]).collect();
        let rgba: Vec<u8> = turned.iter().flat_map(|v| [*v, *v, *v, 255]).collect();
        let want = Turn::detect(&turned, w, h);
        assert_eq!(want.map(|t| t.degrees()), Some(270));
        assert_eq!(Turn::detect(&rgb, w, h), want);
        assert_eq!(Turn::detect(&rgba, w, h), want);
        assert_eq!(want.and_then(|t| t.upright(&rgba)), want.and_then(|t| t.upright(&turned)));
    }

    /// Without ascenders and descenders (capitals, digits, blocks of marks) the way up cannot be
    /// told, and the page is left alone rather than guessed at.
    #[test]
    fn a_page_without_extenders_is_left_alone() {
        let (w, h) = (600u32, 500u32);
        let mut px = vec![250u8; (w * h) as usize];
        for line in 0..8u32 {
            for y in 60 + line * 40..74 + line * 40 {
                for x in 40..w - 40 {
                    // Words and strokes shifted from line to line, as letters are.
                    let (wx, sx) = (x - 40 + line * 13, x + line * 2);
                    if wx % 62 < 50 && sx % 6 < 3 {
                        px[(y * w + x) as usize] = 20;
                    }
                }
            }
        }
        for quarters in 0..4 {
            let (turned, tw, th) = turn(&px, w, h, quarters);
            assert_eq!(Turn::detect(&turned, tw, th), None, "{quarters}");
        }
    }

    #[test]
    fn blank_pages_pictures_and_bad_sizes_are_left_alone() {
        assert_eq!(Turn::detect(&vec![255u8; 400 * 300], 400, 300), None, "blank");
        assert_eq!(Turn::detect(&vec![0u8; 400 * 300], 400, 300), None, "black");
        let disc: Vec<u8> = (0..400 * 300).map(|i| if ((i % 400) as f64 - 200.0).hypot((i / 400) as f64 - 150.0) < 80.0 { 0 } else { 255 }).collect();
        assert_eq!(Turn::detect(&disc, 400, 300), None, "disc");
        assert_eq!(Turn::detect(&[0u8; 7], 2, 2), None);
        assert_eq!(Turn::detect(&[], 0, 0), None);
        assert_eq!(Turn::new(0, 10, 10), None);
        assert_eq!(Turn::new(4, 10, 10), None);
        assert_eq!(Turn::new(1, 0, 10), None);
        assert_eq!(Turn::new(1, u32::MAX, u32::MAX), None, "too large to hold");
        assert_eq!(Turn::new(5, 10, 20).map(|t| (t.degrees(), t.size())), Some((90, (20, 10))));
        let t = Turn::new(2, 4, 4).unwrap();
        assert_eq!(t.upright(&[0u8; 15]), None, "bytes of another image");
        // A one-pixel image turns into itself.
        assert_eq!(Turn::new(1, 1, 1).unwrap().upright(&[7]), Some(vec![7]));
    }

    /// Each corner of the upright copy maps onto the matching corner of the page.
    #[test]
    fn the_copy_maps_back_onto_the_page() {
        let (w, h) = (30.0f32, 20.0f32);
        // The copy's top left (where the first line starts) on the page, for each turn.
        let starts = [(1, [30.0, 0.0]), (2, [30.0, 20.0]), (3, [0.0, 20.0])];
        for (q, start) in starts {
            let t = Turn::new(q, w as u32, h as u32).unwrap();
            assert_eq!(t.to_source(0.0, 0.0), start, "{q}");
            let (cw, ch) = t.size();
            assert_eq!(t.to_source(cw as f32 / 2.0, ch as f32 / 2.0), [w / 2.0, h / 2.0], "{q}: centres");
        }
    }
}
