//! Turning a page scanned sideways or upside down upright before it is read.
//!
//! A sheet fed into a scanner the wrong way round gives a page image whose text runs up or down
//! the page, or stands on its head. [`crate::Ocr::turn`] tells how it is turned, from the lines found
//! on it and by reading a few of them; [`Turn::upright`] makes an upright copy for reading, and
//! [`Turn::to_source`] maps a point of the copy back onto the page image, so the text layer lies along
//! the turned words. The page image itself is not changed.

#![deny(clippy::indexing_slicing)]

use crate::deskew::{MAX_PIXELS, channels, luma};

/// How the text of an image is turned, in clockwise quarter turns (1: its tops point right, 2:
/// upside down, 3: its tops point left), and the upright copy's geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turn {
    quarters: u8,
    source: (u32, u32),
}

impl Turn {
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

    /// The upright copy of a page turned either way is the page again, pixel for pixel.
    #[test]
    fn turned_pages_are_turned_back() {
        let (w, h) = (60u32, 50u32);
        let page: Vec<u8> = (0..w * h).map(|i| (i * 7 % 251) as u8).collect();
        for quarters in 1..=3 {
            let (turned, tw, th) = turn(&page, w, h, quarters);
            let rgba: Vec<u8> = turned.iter().flat_map(|v| [*v, *v, *v, 255]).collect();
            let t = Turn::new(quarters, tw, th).unwrap();
            assert_eq!((t.degrees(), t.size()), (u16::from(quarters) * 90, (w, h)));
            assert_eq!(t.upright(&turned).unwrap(), page, "{quarters}");
            assert_eq!(t.upright(&rgba).unwrap(), page, "{quarters}");
        }
    }

    #[test]
    fn impossible_turns_are_refused() {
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
