//! Turning a page scanned sideways or upside down upright before it is read.
//!
//! A sheet fed into a scanner the wrong way round gives a page image whose text runs up or down
//! the page, or stands on its head. The recognition models read only upright text, so such a page
//! read as nothing or as noise. [`Turn::sideways`] finds whether its lines run along the page,
//! [`Turn::upright`] makes an upright copy for reading, and [`Turn::to_source`] maps a point of
//! the copy back onto the page image, so the text layer lies along the turned words. The page
//! image itself is not changed.
//!
//! Sideways is told from the projection profile ([`crate::deskew`]): across lines of text there are
//! empty rows between the lines, and along them hardly an empty column, since the gaps between words
//! do not line up from line to line. Which of the two ways a page is turned, or whether it stands on
//! its head, is told by reading a few lines ([`crate::Ocr::upside_down`]), which works in any
//! script.

#![deny(clippy::indexing_slicing)]

use crate::deskew::{CELLS, MAX_PIXELS, MIN_CONTRAST, channels, coarse_scores, ink, luma, mean, profile, profile_rows, refine};

/// Sideways text is assumed only when the turned profile has this many times the empty rows of
/// the upright one, and at least [`MIN_GAPS`] of its rows empty (a scanned letter leaves an eighth
/// to a fifth of its rows empty between the lines, and about one column in fifty).
const SIDEWAYS: f64 = 2.0;
/// The least share of empty rows that counts as lines of text turned sideways.
const MIN_GAPS: f64 = 0.1;
/// A row with less ink than this share of the fullest row is a gap between lines.
const GAP: f64 = 0.02;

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
    /// Whether the lines of text of an image (grey, RGB or RGBA bytes, `width` × `height` pixels)
    /// run along it instead of across: the turn by one quarter, which may turn out to be three
    /// ([`Turn::reversed`]). `None` for a page whose lines run across, a blank one, a picture, or
    /// bytes of the wrong length. Text slanted up to [`crate::deskew::MAX_DEGREES`] is recognised as
    /// well.
    pub fn sideways(pixels: &[u8], width: u32, height: u32) -> Option<Turn> {
        let (points, _) = ink(pixels, width, height, CELLS)?;
        let mut rows = profile_rows(width, height);
        // With the lines across the image and with them along it: the best angle's score, the
        // average score and the gaps between the lines.
        let mut best = |quarters: u8| {
            let turned = in_copy(&points, quarters);
            let coarse = coarse_scores(&turned, &mut rows);
            let (angle, score) = refine(&turned, &coarse, &mut rows);
            profile(&turned, angle, &mut rows);
            (score, mean(&coarse), gaps(&rows))
        };
        let (across, along) = (best(0), best(1));
        let lines = along.1 > 0.0 && along.0 >= along.1 * MIN_CONTRAST;
        (lines && along.2 >= MIN_GAPS && along.2 >= across.2 * SIDEWAYS).then(|| Turn::new(1, width, height))?
    }

    /// The turn by two more quarters of an image `width` × `height`: of this one, or of an upright
    /// page. `None` when that makes it upright.
    pub fn reversed(turn: Option<Turn>, width: u32, height: u32) -> Option<Turn> {
        Turn::new(turn.map_or(2, |t| t.quarters + 2), width, height)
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

    /// A grey page of lines of word-like marks, shifted from line to line as letters are.
    fn page(w: u32, h: u32) -> Vec<u8> {
        let mut px = vec![250u8; (w * h) as usize];
        for line in 0..8u32 {
            for y in 60 + line * 40..74 + line * 40 {
                for x in 40..w - 40 {
                    let (wx, sx) = (x - 40 + line * 13, x + line * 2);
                    if wx % 62 < 50 && sx % 6 < 3 {
                        px[(y * w + x) as usize] = 20;
                    }
                }
            }
        }
        px
    }

    #[test]
    fn finds_lines_that_run_along_the_page() {
        let (w, h) = (600u32, 500u32);
        let page = page(w, h);
        for quarters in 0..4 {
            let (turned, tw, th) = turn(&page, w, h, quarters);
            let rgba: Vec<u8> = turned.iter().flat_map(|v| [*v, *v, *v, 255]).collect();
            let found = Turn::sideways(&turned, tw, th);
            assert_eq!(found.map(|t| t.degrees()), (quarters % 2 == 1).then_some(90), "{quarters}");
            assert_eq!(Turn::sideways(&rgba, tw, th), found);
            // The upright copy is the page again, pixel for pixel, once the way up is known.
            let right = if quarters >= 2 { Turn::reversed(found, tw, th) } else { found };
            let Some(right) = right else { continue };
            assert_eq!((right.degrees(), right.size()), (u16::from(quarters) * 90, (w, h)));
            assert_eq!(right.upright(&turned).unwrap(), page, "{quarters}");
            assert_eq!(right.upright(&rgba).unwrap(), page, "{quarters}");
        }
        assert_eq!(Turn::reversed(Turn::new(2, w, h), w, h), None);
    }

    #[test]
    fn blank_pages_pictures_and_bad_sizes_are_left_alone() {
        assert_eq!(Turn::sideways(&vec![255u8; 400 * 300], 400, 300), None, "blank");
        assert_eq!(Turn::sideways(&vec![0u8; 400 * 300], 400, 300), None, "black");
        let disc: Vec<u8> = (0..400 * 300).map(|i| if ((i % 400) as f64 - 200.0).hypot((i / 400) as f64 - 150.0) < 80.0 { 0 } else { 255 }).collect();
        assert_eq!(Turn::sideways(&disc, 400, 300), None, "disc");
        assert_eq!(Turn::sideways(&[0u8; 7], 2, 2), None);
        assert_eq!(Turn::sideways(&[], 0, 0), None);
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
