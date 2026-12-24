//! Reading text in many scripts with the PP-OCR models (PaddleOCR, Apache-2.0; ATTRIBUTION.toml).
//!
//! One model finds the lines of text ([`crate::lines`]); a second reads each line, cut out level
//! and scaled to [`HEIGHT`] pixels high. It gives, for each step of [`STEP`] pixels along the line,
//! how likely each character is; the likeliest ones, with repeats and blanks dropped
//! (connectionist temporal classification), are the text. A step also says where along the line a
//! character is, so words are placed where they stand, tight around their ink.

#![deny(clippy::indexing_slicing)]

use std::path::Path;

use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, NdTensorView, Tensor};

use crate::deskew::{channels, otsu};
use crate::lines::{LineBox, Thresholds, find, reading_order};
use crate::{Language, Line, OcrError, Word, alphabet};

/// The longer side of the image lines are looked for in, in pixels: about 150 dpi for a page.
const FIND_SIDE: u32 = 1600;
/// The finder's image sides are multiples of this.
const FIND_MULTIPLE: u32 = 32;
/// The finder's published thresholds.
const THRESHOLDS: Thresholds = Thresholds { pixel: 0.2, line: 0.45, grow: 1.4 };
/// How much longer than found a line is cut out, in line heights: the finder cuts close, and a first or
/// last letter without its edge is misread or lost.
const MARGIN: f32 = 0.3;
/// A line is read at this height, in pixels.
const HEIGHT: usize = 48;
/// The width of one step of the reader, in pixels of the scaled line.
const STEP: usize = 8;
/// The widest scaled line; a longer one is squeezed.
const MAX_WIDTH: usize = 4800;
/// A line read with less certainty than this (the average over its characters) is not text.
const MIN_CONFIDENCE: f32 = 0.5;

/// How many lines are read both ways to tell which way up a page is.
const PROBED_LINES: usize = 3;
/// Fewer characters than this don't tell which way up a page is.
const PROBED_CHARACTERS: usize = 4;
/// Lines read with this certainty are upright: upside down, none of the scripts comes near it.
const CLEAR: f32 = 0.9;
/// Lines read with less certainty than this are not legible. (Synthetic scans: 0.92 and more
/// upright, 0.77 and less upside down.)
const LEGIBLE: f32 = 0.8;

/// A line cut out of an image: grey, `width` × [`HEIGHT`].
struct Strip {
    grey: Vec<f32>,
    rgb: NdTensor<f32, 4>,
    width: usize,
}

/// The characters read on a line: the class, the step it was read at and how certain it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Read {
    class: usize,
    step: usize,
    confidence: f32,
}

/// Lines of text in an image, found but not yet read.
pub struct Found<'a> {
    image: Image<'a>,
    /// In reading order.
    pub boxes: Vec<LineBox>,
}

#[derive(Clone, Copy)]
struct Image<'a> {
    pixels: &'a [u8],
    width: usize,
    height: usize,
    channels: usize,
}

impl Image<'_> {
    /// The colour at a point (pixels, y down), between the four pixels around it; white outside.
    fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let (fx, fy) = (x - 0.5, y - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let mut out = [0f32; 3];
        for (dx, dy, share) in [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)] {
            let px = self.pixel(x0.saturating_add(dx), y0.saturating_add(dy));
            out.iter_mut().zip(px).for_each(|(o, v)| *o += share * f32::from(v));
        }
        out
    }

    fn pixel(&self, x: i64, y: i64) -> [u8; 3] {
        const WHITE: [u8; 3] = [255; 3];
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else { return WHITE };
        if x >= self.width || y >= self.height {
            return WHITE;
        }
        let at = (y * self.width + x) * self.channels;
        match self.pixels.get(at..at + self.channels) {
            Some([r, g, b, ..]) => [*r, *g, *b],
            Some([v, ..]) => [*v; 3],
            _ => WHITE,
        }
    }

    /// The colour of the pixel `at` in a copy whose pixels each cover `scale` of the image's: the
    /// average of the whole pixels it covers.
    fn block(&self, at: [usize; 2], scale: [f32; 2]) -> [f32; 3] {
        let from = [at[0] as f32 * scale[0], at[1] as f32 * scale[1]].map(|v| v as i64);
        let n = scale.map(|s| (s.round() as i64).max(1));
        let mut sum = [0u32; 3];
        for y in from[1]..from[1].saturating_add(n[1]) {
            for x in from[0]..from[0].saturating_add(n[0]) {
                sum.iter_mut().zip(self.pixel(x, y)).for_each(|(s, v)| *s = s.saturating_add(u32::from(v)));
            }
        }
        sum.map(|s| s as f32 / (n[0] * n[1]) as f32)
    }

    /// The average colour of the `side` × `side` pixels' worth of image around a point, turned by
    /// `angle`, from `n` × `n` samples: what a pixel of a smaller copy shows.
    fn average(&self, x: f32, y: f32, side: [f32; 2], n: usize, (sin, cos): (f32, f32)) -> [f32; 3] {
        let mut sum = [0f32; 3];
        for j in 0..n {
            for i in 0..n {
                let (u, v) = (side[0] * ((i as f32 + 0.5) / n as f32 - 0.5), side[1] * ((j as f32 + 0.5) / n as f32 - 0.5));
                let px = self.at(x + cos * u - sin * v, y + sin * u + cos * v);
                sum.iter_mut().zip(px).for_each(|(s, p)| *s += p);
            }
        }
        sum.map(|s| s / (n * n) as f32)
    }
}

/// How many samples a side make up a pixel that covers `scale` source pixels.
fn samples(scale: f32) -> usize {
    (scale.ceil() as usize).clamp(1, 4)
}

fn failed(e: impl std::fmt::Display) -> OcrError {
    OcrError::Recognize(e.to_string())
}

fn run(model: &rten::Model, input: NdTensorView<f32, 4>) -> Result<Tensor<f32>, OcrError> {
    let out = model.run_one(input.into(), None).map_err(failed)?;
    out.try_into().map_err(|_| failed("the model gave no numbers"))
}

fn load(path: &Path) -> Result<rten::Model, OcrError> {
    rten::Model::load_file(path).map_err(|e| OcrError::Load(path.display().to_string(), e.to_string()))
}

/// Finds lines of text, in any script.
pub struct Finder {
    model: rten::Model,
}

impl Finder {
    pub fn load(path: &Path) -> Result<Finder, OcrError> {
        Ok(Finder { model: load(path)? })
    }

    /// The lines of text in an image (grey, RGB or RGBA bytes, `width` × `height` pixels).
    pub fn find<'a>(&self, pixels: &'a [u8], width: u32, height: u32) -> Result<Found<'a>, OcrError> {
        let channels = channels(pixels.len(), width, height).ok_or(OcrError::EmptyImage)?;
        let image = Image { pixels, width: width as usize, height: height as usize, channels };
        // A smaller copy (never an enlarged one), its sides rounded to what the model takes.
        let scale = (FIND_SIDE as f32 / width.max(height) as f32).min(1.0);
        let side = |n: u32| ((n as f32 * scale / FIND_MULTIPLE as f32).round() as usize).max(1) * FIND_MULTIPLE as usize;
        let (w, h) = (side(width), side(height));
        let (kx, ky) = (width as f32 / w as f32, height as f32 / h as f32);
        // Blue, green, red, each less its mean and over its spread in the training images.
        const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
        const SPREAD: [f32; 3] = [0.229, 0.224, 0.225];
        let mut input = NdTensor::<f32, 4>::zeros([1, 3, h, w]);
        for y in 0..h {
            for x in 0..w {
                let [r, g, b] = image.block([x, y], [kx, ky]);
                for (c, ((v, mean), spread)) in [b, g, r].into_iter().zip(MEAN).zip(SPREAD).enumerate() {
                    if let Some(o) = input.get_mut([0, c, y, x]) {
                        *o = (v / 255.0 - mean) / spread;
                    }
                }
            }
        }
        let out = run(&self.model, input.view())?;
        let map: Vec<f32> = match out.shape() {
            [1, 1, mh, mw] if (*mh, *mw) == (h, w) => out.iter().copied().collect(),
            shape => return Err(failed(format!("the text finder gave a map of {shape:?} for {w} × {h}"))),
        };
        let found = find(&map, w, h, THRESHOLDS);
        // Back to the image's own pixels (the two scales differ by rounding only).
        let boxes: Vec<LineBox> = found
            .into_iter()
            .map(|b| {
                let height = b.size[1] * ky;
                LineBox { center: [b.center[0] * kx, b.center[1] * ky], size: [b.size[0] * kx + MARGIN * height, height], angle: b.angle }
            })
            .collect();
        let order = reading_order(&boxes);
        Ok(Found { image, boxes: order.iter().filter_map(|i| boxes.get(*i).copied()).collect() })
    }
}

/// Reads lines of text in the scripts its model knows.
pub struct Reader {
    model: rten::Model,
    /// The characters by class; class 0 is the blank and the last one the space.
    characters: Vec<String>,
}

impl Reader {
    /// Load a model and the configuration that lists its characters.
    pub fn load(model: &Path, config: &Path) -> Result<Reader, OcrError> {
        let bad = |e: String| OcrError::Load(config.display().to_string(), e);
        let text = std::fs::read_to_string(config).map_err(|e| bad(e.to_string()))?;
        let mut characters = vec![String::new()];
        characters.extend(alphabet::parse(&text).ok_or_else(|| bad("no list of characters".into()))?);
        characters.push(" ".into());
        Ok(Reader { model: load(model)?, characters })
    }

    /// Whether the model can give every character of `text`.
    pub fn knows(&self, text: &str) -> bool {
        text.chars().all(|c| self.characters.iter().any(|k| k.chars().eq([c])))
    }

    /// Read the lines found in an image, written in `language`. Lines that turn out not to be text
    /// are left out.
    pub fn read(&self, found: &Found, language: &Language) -> Result<Vec<Line>, OcrError> {
        let weights: Vec<f32> = self.characters.iter().map(|c| language.weight(c)).collect();
        let mut out = Vec::new();
        for b in &found.boxes {
            let Some(strip) = cut(&found.image, b, false) else { continue };
            let read = self.classes(&strip, &weights)?;
            if confidence(&read) < MIN_CONFIDENCE {
                continue;
            }
            let words = words(&read, &self.characters, &strip);
            let scale = [b.size[0] / strip.width as f32, b.size[1] / HEIGHT as f32];
            let words: Vec<Word> = words
                .into_iter()
                .map(|(text, [l, t, r, d])| Word {
                    text: language.mend(text),
                    rect: b.bounds(l * scale[0], t * scale[1], r * scale[0], d * scale[1]),
                })
                .collect();
            if !words.is_empty() {
                out.push(Line { words });
            }
        }
        Ok(out)
    }

    /// Whether the lines found stand on their heads, told by reading the longest few both ways:
    /// upside down, a line gives a third of its characters or fewer, and doubtful ones. `None` when
    /// neither way gives text to judge by.
    pub fn upside_down(&self, found: &Found) -> Result<Option<bool>, OcrError> {
        let even = vec![1.0; self.characters.len()];
        let mut longest: Vec<&LineBox> = found.boxes.iter().collect();
        longest.sort_by(|a, b| b.size[0].total_cmp(&a.size[0]));
        longest.truncate(PROBED_LINES);
        let read = |flipped: bool| -> Result<Vec<Read>, OcrError> {
            let mut all = Vec::new();
            for b in &longest {
                if let Some(strip) = cut(&found.image, b, flipped) {
                    all.extend(self.classes(&strip, &even)?);
                }
            }
            Ok(all)
        };
        let upright = read(false)?;
        if upright.len() >= PROBED_CHARACTERS && confidence(&upright) >= CLEAR {
            return Ok(Some(false));
        }
        Ok(way_up(&upright, &read(true)?))
    }

    /// The likeliest class of each step of a line (each class counting by its weight), repeats and
    /// blanks dropped.
    fn classes(&self, strip: &Strip, weights: &[f32]) -> Result<Vec<Read>, OcrError> {
        let out = run(&self.model, strip.rgb.view())?;
        let classes = match out.shape() {
            [1, _, n] if *n == self.characters.len() => *n,
            shape => return Err(failed(format!("the text reader gave {shape:?} for {} characters", self.characters.len()))),
        };
        let all: Vec<f32> = out.iter().copied().collect();
        let even = vec![1.0; classes];
        let mut read = Vec::new();
        let mut last = 0;
        for (step, row) in all.chunks_exact(classes.max(1)).enumerate() {
            let best = |weights: &[f32], from: usize| {
                row.iter().zip(weights).map(|(p, w)| p * w).enumerate().skip(from).fold((0, f32::MIN), |b, c| if c.1 > b.1 { c } else { b }).0
            };
            // Whether there is a character here is the model's word; the weights only choose which.
            let class = if best(&even, 0) == 0 { 0 } else { best(weights, 1) };
            let confidence = row.get(class).copied().unwrap_or(0.0);
            if class != 0 && class != last {
                read.push(Read { class, step, confidence });
            }
            last = class;
        }
        Ok(read)
    }
}

/// Whether text read as `upright` one way and as `flipped` the other stands on its head.
fn way_up(upright: &[Read], flipped: &[Read]) -> Option<bool> {
    // How many characters there are, each as far as it is certain.
    let sum = |r: &[Read]| r.iter().map(|r| r.confidence).sum::<f32>();
    let clear = |r: &[Read], other: &[Read]| r.len() >= PROBED_CHARACTERS && confidence(r) >= LEGIBLE && sum(r) >= sum(other) * 1.5;
    match (clear(upright, flipped), clear(flipped, upright)) {
        (true, _) => Some(false),
        (_, true) => Some(true),
        _ => None,
    }
}

fn confidence(read: &[Read]) -> f32 {
    read.iter().map(|r| r.confidence).sum::<f32>() / read.len().max(1) as f32
}

/// Cut a line out of an image, level and [`HEIGHT`] pixels high (`flipped`: upside down).
fn cut(image: &Image, b: &LineBox, flipped: bool) -> Option<Strip> {
    if !(b.size[0] >= 1.0 && b.size[1] >= 1.0) {
        return None;
    }
    // Whole steps, and at least a few of them.
    let steps = (b.size[0] * HEIGHT as f32 / b.size[1] / STEP as f32).ceil() as usize;
    let width = steps.clamp(4, MAX_WIDTH / STEP) * STEP;
    let side = [b.size[0] / width as f32, b.size[1] / HEIGHT as f32];
    let n = samples(side[0].max(side[1]));
    let turn = b.angle.sin_cos();
    let mut rgb = NdTensor::<f32, 4>::zeros([1, 3, HEIGHT, width]);
    let mut grey = Vec::with_capacity(width * HEIGHT);
    for y in 0..HEIGHT {
        for x in 0..width {
            let (px, py) = if flipped { (width - 1 - x, HEIGHT - 1 - y) } else { (x, y) };
            let [cx, cy] = b.at((px as f32 + 0.5) * side[0], (py as f32 + 0.5) * side[1]);
            let [r, g, bl] = image.average(cx, cy, side, n, turn);
            grey.push(0.299 * r + 0.587 * g + 0.114 * bl);
            for (c, v) in [bl, g, r].into_iter().enumerate() {
                if let Some(o) = rgb.get_mut([0, c, y, x]) {
                    *o = v / 127.5 - 1.0;
                }
            }
        }
    }
    Some(Strip { grey, rgb, width })
}

/// Which pixels of a strip are ink: the rarer side of Otsu's threshold, so light text on a dark
/// ground counts as well.
fn ink(strip: &Strip) -> Vec<bool> {
    let mut hist = [0u64; 256];
    for v in &strip.grey {
        if let Some(h) = hist.get_mut(v.round().clamp(0.0, 255.0) as usize) {
            *h += 1;
        }
    }
    let level = f32::from(otsu(&hist)) + 0.5;
    let dark: Vec<bool> = strip.grey.iter().map(|v| *v < level).collect();
    let many = dark.iter().filter(|d| **d).count() * 2 > dark.len();
    dark.into_iter().map(|d| d != many).collect()
}

/// Split what was read on a line at its spaces, and put each word in a box `[left, top, right,
/// bottom]` tight around its ink, in pixels of the strip.
fn words(read: &[Read], characters: &[String], strip: &Strip) -> Vec<(String, [f32; 4])> {
    let ink = ink(strip);
    let line = tight(&ink, strip.width, 0, strip.width);
    let mut inked = vec![false; strip.width];
    for row in ink.chunks_exact(strip.width.max(1)) {
        inked.iter_mut().zip(row).for_each(|(c, i)| *c |= *i);
    }
    let middle = |r: &Read| (r.step * STEP + STEP / 2).min(strip.width);
    let space = |r: &Read| characters.get(r.class).is_none_or(|c| c.trim().is_empty());
    let mut out: Vec<(String, [f32; 4])> = Vec::new();
    let mut from = 0;
    let mut runs = read.chunk_by(|a, b| space(a) == space(b)).filter(|r| r.first().is_some_and(|f| !space(f))).peekable();
    while let Some(word) = runs.next() {
        // The model sees a space somewhere near the gap; the gap itself is the widest one between
        // the letters on its two sides.
        let to = match (word.last(), runs.peek().and_then(|next| next.first())) {
            (Some(last), Some(next)) => gap(&inked, middle(last), middle(next)),
            _ => strip.width,
        };
        let text: String = word.iter().filter_map(|r| characters.get(r.class)).map(String::as_str).collect();
        let [l, mut t, r, mut b] = tight(&ink, strip.width, from, to);
        if !text.chars().any(char::is_alphanumeric) {
            // A dash or a quotation mark says nothing about the size of the text: the line does.
            [_, t, _, b] = line;
        }
        out.push((text, [l, t, r, b]));
        from = to;
    }
    out
}

/// The middle of the widest run of columns without ink between `from` and `to`, or halfway when
/// there is none.
fn gap(inked: &[bool], from: usize, to: usize) -> usize {
    let mut best = (0, (from + to) / 2);
    let mut start = from;
    for (x, ink) in inked.iter().enumerate().take(to.saturating_add(1)).skip(from) {
        if *ink {
            start = x + 1;
        } else if x + 1 - start > best.0 {
            best = (x + 1 - start, (start + x).div_ceil(2));
        }
    }
    best.1
}

/// The box around the ink between columns `from` and `to`; the whole part when there is none.
fn tight(ink: &[bool], width: usize, from: usize, to: usize) -> [f32; 4] {
    let to = to.min(width).max(from.saturating_add(1));
    let mut b: Option<[usize; 4]> = None;
    for (y, row) in ink.chunks_exact(width.max(1)).enumerate() {
        for (x, _) in row.iter().enumerate().take(to).skip(from).filter(|(_, i)| **i) {
            b = Some(b.map_or([x, y, x + 1, y + 1], |[l, t, r, d]| [l.min(x), t.min(y), r.max(x + 1), d.max(y + 1)]));
        }
    }
    b.unwrap_or([from, 0, to, HEIGHT]).map(|v| v as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(width: usize, bars: &[(usize, usize, usize, usize)], paper: f32, ink: f32) -> Strip {
        let mut grey = vec![paper; width * HEIGHT];
        for (l, t, r, b) in bars {
            for y in *t..*b {
                grey[y * width + l..y * width + r].fill(ink);
            }
        }
        Strip { grey, rgb: NdTensor::zeros([1, 3, HEIGHT, width]), width }
    }

    fn read(classes: &[(usize, usize)]) -> Vec<Read> {
        classes.iter().map(|(class, step)| Read { class: *class, step: *step, confidence: 0.9 }).collect()
    }

    /// Words are split at spaces and placed tight around their own ink, on dark ground too.
    #[test]
    fn words_are_placed_around_their_ink() {
        let characters: Vec<String> = ["", "a", "b", " "].map(String::from).to_vec();
        // "ab" from 10 to 50, "b" from 90 to 110 and higher up.
        let bars = [(10, 20, 50, 40), (90, 8, 110, 40)];
        for (paper, ink) in [(240.0, 20.0), (10.0, 230.0)] {
            let s = strip(128, &bars, paper, ink);
            let w = words(&read(&[(1, 2), (2, 5), (3, 8), (2, 12)]), &characters, &s);
            assert_eq!(w, [("ab".to_string(), [10.0, 20.0, 50.0, 40.0]), ("b".to_string(), [90.0, 8.0, 110.0, 40.0])]);
        }
        // The space is seen a little early, over the end of the first word: the gap still counts.
        let s = strip(128, &bars, 240.0, 20.0);
        let w = words(&read(&[(1, 2), (2, 4), (3, 5), (2, 12)]), &characters, &s);
        assert_eq!(w.iter().map(|w| [w.1[0], w.1[2]]).collect::<Vec<_>>(), [[10.0, 50.0], [90.0, 110.0]]);
        // A mark on its own is as high as the line.
        let s = strip(128, &[(10, 10, 50, 40), (90, 24, 110, 28)], 240.0, 20.0);
        let marks: Vec<String> = ["", "a", "—", " "].map(String::from).to_vec();
        assert_eq!(words(&read(&[(1, 3), (3, 8), (2, 12)]), &marks, &s)[1].1, [90.0, 10.0, 110.0, 40.0]);
        // Spaces at the ends or in a row make no empty words, and a class out of range is one.
        let s = strip(64, &[], 200.0, 0.0);
        let w = words(&read(&[(3, 0), (1, 2), (3, 4), (3, 5), (99, 6)]), &characters, &s);
        assert_eq!(w.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), ["a"]);
        assert!(words(&[], &characters, &s).is_empty());
    }

    #[test]
    fn the_way_up_is_the_one_that_gives_more_text() {
        let r = |n: usize, confidence: f32| vec![Read { class: 1, step: 0, confidence }; n];
        assert_eq!(way_up(&r(60, 0.85), &r(20, 0.6)), Some(false));
        assert_eq!(way_up(&r(20, 0.7), &r(60, 0.95)), Some(true));
        assert_eq!(way_up(&r(20, 0.5), &r(18, 0.6)), None, "no text either way");
        assert_eq!(way_up(&r(20, 0.9), &r(19, 0.9)), None, "the same both ways");
        assert_eq!(way_up(&r(2, 0.95), &r(0, 0.0)), None, "too little to tell");
        assert_eq!(way_up(&[], &[]), None);
    }

    /// A slanted line is cut out level.
    #[test]
    fn a_line_is_cut_out_level() {
        let (w, h) = (300usize, 200usize);
        let b = LineBox { center: [150.0, 100.0], size: [200.0, 24.0], angle: 0.2 };
        let (sin, cos) = 0.2f32.sin_cos();
        let pixels: Vec<u8> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 + 0.5 - 150.0, (i / w) as f32 + 0.5 - 100.0);
                // Ink in the upper half of the box only.
                let (u, v) = (cos * x + sin * y, -sin * x + cos * y);
                if u.abs() < 100.0 && (-12.0..0.0).contains(&v) { 0 } else { 255 }
            })
            .collect();
        let image = Image { pixels: &pixels, width: w, height: h, channels: 1 };
        let row = |s: &Strip, y: usize| s.grey[y * s.width..(y + 1) * s.width].iter().sum::<f32>() / s.width as f32;
        let s = cut(&image, &b, false).unwrap();
        assert_eq!(s.width, 400);
        assert!(row(&s, 12) < 10.0 && row(&s, 36) > 245.0, "{} {}", row(&s, 12), row(&s, 36));
        let s = cut(&image, &b, true).unwrap();
        assert!(row(&s, 12) > 245.0 && row(&s, 36) < 10.0, "upside down");
        assert!(cut(&image, &LineBox { size: [f32::NAN, 5.0], ..b }, false).is_none());
        assert!(cut(&image, &LineBox { size: [0.0, 5.0], ..b }, false).is_none());
        // Far outside the image there is only paper.
        let s = cut(&image, &LineBox { center: [1e30, -1e30], ..b }, false).unwrap();
        assert!(s.grey.iter().all(|v| *v > 254.0));
    }
}
