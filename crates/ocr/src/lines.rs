//! From a text-probability map to lines of text: where they are, and the order they are read in.
//!
//! The detection model gives, for each pixel, how likely it is to lie in the core of a line of
//! text (differentiable binarization, Liao et al., 2020). [`find`] groups the likely pixels,
//! fits a turned box to each group and grows it back to the line's full height; [`reading_order`]
//! sorts the boxes.

#![deny(clippy::indexing_slicing)]

/// A line of text on an image: a box turned by `angle`, in pixels (y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineBox {
    /// The centre.
    pub center: [f32; 2],
    /// The length along the text and the height across it.
    pub size: [f32; 2],
    /// The direction of the text, in radians (positive: it runs down to the right; around a
    /// quarter turn it is a column, running down).
    pub angle: f32,
}

impl LineBox {
    /// Whether the text runs down the image rather than across it.
    pub fn is_column(&self) -> bool {
        self.angle > std::f32::consts::FRAC_PI_4
    }

    /// The image point at `along` (from the box's left end) and `down` (from its top).
    pub fn at(&self, along: f32, down: f32) -> [f32; 2] {
        let (sin, cos) = self.angle.sin_cos();
        let (x, y) = (along - self.size[0] / 2.0, down - self.size[1] / 2.0);
        [self.center[0] + cos * x - sin * y, self.center[1] + sin * x + cos * y]
    }

    /// The upright box `[left, top, right, bottom]` around the part from `(l, t)` to `(r, b)`,
    /// in the coordinates of [`LineBox::at`].
    pub fn bounds(&self, l: f32, t: f32, r: f32, b: f32) -> [f32; 4] {
        let corners = [self.at(l, t), self.at(r, t), self.at(l, b), self.at(r, b)];
        corners.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, [x, y]| [a[0].min(*x), a[1].min(*y), a[2].max(*x), a[3].max(*y)])
    }
}

/// How the probability map is read; the values the model was published with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    /// A pixel at least this likely belongs to a line.
    pub pixel: f32,
    /// A group is a line if its pixels are at least this likely on average.
    pub line: f32,
    /// How far the box is grown: this times its area over its perimeter.
    pub grow: f32,
}

/// At most this many lines are taken from one image.
const MAX_LINES: usize = 3000;
/// A group of fewer pixels than this is a speck.
const MIN_PIXELS: usize = 12;

/// The lines of text in a probability `map` of `width` × `height` (row by row), in its pixels.
pub fn find(map: &[f32], width: usize, height: usize, th: Thresholds) -> Vec<LineBox> {
    if width == 0 || height == 0 || width.checked_mul(height) != Some(map.len()) {
        return Vec::new();
    }
    let mut seen: Vec<bool> = map.iter().map(|p| p.is_nan() || *p < th.pixel).collect();
    let mut out = Vec::new();
    let (mut stack, mut group) = (Vec::new(), Vec::new());
    for start in 0..map.len() {
        if seen.get(start).copied().unwrap_or(true) {
            continue;
        }
        // The pixels connected to this one, diagonals included.
        group.clear();
        stack.push(start);
        if let Some(s) = seen.get_mut(start) {
            *s = true;
        }
        while let Some(i) = stack.pop() {
            group.push(i);
            let (x, y) = (i % width, i / width);
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let n = ny * width + nx;
                    if let Some(s) = seen.get_mut(n).filter(|s| !**s) {
                        *s = true;
                        stack.push(n);
                    }
                }
            }
        }
        if group.len() < MIN_PIXELS {
            continue;
        }
        let mean = group.iter().filter_map(|i| map.get(*i)).sum::<f32>() / group.len() as f32;
        if mean < th.line {
            continue;
        }
        if let Some(b) = fit(&group, width, th.grow) {
            out.push(b);
            if out.len() >= MAX_LINES {
                break;
            }
        }
    }
    out
}

/// The box around a group of pixels, turned along its longer direction, grown by `grow`.
fn fit(group: &[usize], width: usize, grow: f32) -> Option<LineBox> {
    let points = || group.iter().map(|i| [(i % width) as f64 + 0.5, (i / width) as f64 + 0.5]);
    let n = group.len().max(1) as f64;
    let (sx, sy) = points().fold((0.0, 0.0), |a, [x, y]| (a.0 + x, a.1 + y));
    let (mx, my) = (sx / n, sy / n);
    let (xx, yy, xy) = points().fold((0.0, 0.0, 0.0), |a, [x, y]| (a.0 + (x - mx).powi(2), a.1 + (y - my).powi(2), a.2 + (x - mx) * (y - my)));
    // The main axis of the pixels. A group that is not clearly longer than wide (a single letter)
    // has no direction of its own: it is taken as level. One steeper than 45° is a column.
    let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
    let spread = ((xx - yy).powi(2) + 4.0 * xy * xy).sqrt();
    let long = xx + yy > 0.0 && spread / (xx + yy) > 0.9;
    let angle = match angle {
        _ if !long => 0.0,
        a if a < -std::f64::consts::FRAC_PI_4 => a + std::f64::consts::PI,
        a => a,
    };
    let (sin, cos) = angle.sin_cos();
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for [x, y] in points() {
        let (u, v) = (cos * (x - mx) + sin * (y - my), -sin * (x - mx) + cos * (y - my));
        b = [b[0].min(u), b[1].min(v), b[2].max(u), b[3].max(v)];
    }
    let (w, h) = (b[2] - b[0] + 1.0, b[3] - b[1] + 1.0);
    let more = w * h * f64::from(grow) / (2.0 * (w + h));
    let (cu, cv) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let center = [(mx + cos * cu - sin * cv) as f32, (my + sin * cu + cos * cv) as f32];
    let size = [(w + 2.0 * more) as f32, (h + 2.0 * more) as f32];
    (size.iter().chain(&center).all(|v| v.is_finite()) && size[1] >= 3.0).then_some(LineBox { center, size, angle: angle as f32 })
}

/// Columns side by side are read one after the other only when each holds at least this many
/// lines; fewer are the cells of a table's row.
const MIN_COLUMN_LINES: usize = 3;
/// The lines of a column of prose are at least this many times as long as they are high (the
/// middle one of the column); shorter ones are a table's cells.
const PROSE: f32 = 8.0;
/// How deep a page is cut into blocks.
const MAX_DEPTH: usize = 32;

/// Whether most of the text in `boxes` runs down the image.
pub fn in_columns(boxes: &[LineBox]) -> bool {
    let length = |column: bool| boxes.iter().filter(|b| b.is_column() == column).map(|b| b.size[0]).sum::<f32>();
    length(true) > length(false)
}

/// On a page written in columns, boxes that are higher than wide are columns too, though too short to
/// show it by themselves.
pub fn stand_up(boxes: &mut [LineBox]) {
    if !in_columns(boxes) {
        return;
    }
    for b in boxes.iter_mut().filter(|b| !b.is_column() && b.size[1] > b.size[0] * 1.4) {
        *b = LineBox { size: [b.size[1], b.size[0]], angle: std::f32::consts::FRAC_PI_2, ..*b };
    }
}

/// The order `boxes` are read in, as indices: from top to bottom and left to right, one column of
/// prose after the other; when most run down the page, from right to left.
pub fn reading_order(boxes: &[LineBox]) -> Vec<usize> {
    let columns = in_columns(boxes);
    let bounds: Vec<(usize, [f32; 4])> = boxes
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let [l, t, r, d] = b.bounds(0.0, 0.0, b.size[0], b.size[1]);
            // Turned a quarter back, columns from right to left are lines from top to bottom.
            (i, if columns { [t, -r, d, -l] } else { [l, t, r, d] })
        })
        .collect();
    let mut out = Vec::with_capacity(boxes.len());
    order(bounds, MAX_DEPTH, &mut out);
    out
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

type Item = (usize, [f32; 4]);

fn height(i: &Item) -> f32 {
    i.1[3] - i.1[1]
}

/// Cut `items` where nothing crosses a line at right angles to `axis` (0: between columns, 1:
/// between rows), wherever at least `gap` is empty.
fn cut(mut items: Vec<Item>, axis: usize, gap: f32) -> Vec<Vec<Item>> {
    let lo = |i: &Item| if axis == 0 { i.1[0] } else { i.1[1] };
    let hi = |i: &Item| if axis == 0 { i.1[2] } else { i.1[3] };
    items.sort_by(|a, b| lo(a).total_cmp(&lo(b)));
    let mut out: Vec<Vec<Item>> = Vec::new();
    let mut end = f32::MIN;
    for i in items {
        match out.last_mut() {
            Some(block) if lo(&i) < end + gap => block.push(i),
            _ => out.push(vec![i]),
        }
        end = end.max(hi(&i));
    }
    out
}

fn order(items: Vec<Item>, depth: usize, out: &mut Vec<usize>) {
    if items.len() < 2 || depth == 0 {
        rows(items, out);
        return;
    }
    let line = median(items.iter().map(height).collect());
    // Columns of prose, with a gap between them at least as wide as a line is high.
    let columns = cut(items.clone(), 0, line * 0.8);
    let prose = |c: &Vec<Item>| {
        c.len() >= MIN_COLUMN_LINES && median(c.iter().map(|i| i.1[2] - i.1[0]).collect()) >= PROSE * median(c.iter().map(height).collect())
    };
    if columns.len() > 1 && columns.iter().all(prose) {
        columns.into_iter().for_each(|c| order(c, depth - 1, out));
        return;
    }
    // Blocks one below the other: a gap wider than between the lines of a paragraph, so a heading
    // or a table over two columns is split from them.
    let blocks = cut(items.clone(), 1, line * 0.6);
    if blocks.len() > 1 {
        blocks.into_iter().for_each(|b| order(b, depth - 1, out));
        return;
    }
    rows(items, out);
}

/// Lines beside each other (their middles within half a line) left to right, rows top to bottom.
fn rows(mut items: Vec<Item>, out: &mut Vec<usize>) {
    let mid = |i: &Item| (i.1[1] + i.1[3]) / 2.0;
    items.sort_by(|a, b| mid(a).total_cmp(&mid(b)));
    let mut row: Vec<Item> = Vec::new();
    let mut flush = |row: &mut Vec<Item>| {
        row.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
        out.extend(row.drain(..).map(|i| i.0));
    };
    for i in items {
        if row.first().is_some_and(|f| mid(&i) - mid(f) > height(f).min(height(&i)) / 2.0) {
            flush(&mut row);
        }
        row.push(i);
    }
    flush(&mut row);
}

#[cfg(test)]
mod tests {
    use super::*;

    const TH: Thresholds = Thresholds { pixel: 0.2, line: 0.45, grow: 1.4 };

    /// A map with bars of likely pixels: centre, size and angle in degrees.
    fn map(w: usize, h: usize, bars: &[([f32; 2], [f32; 2], f32)]) -> Vec<f32> {
        let mut m = vec![0.02f32; w * h];
        for (c, s, deg) in bars {
            let (sin, cos) = deg.to_radians().sin_cos();
            for y in 0..h {
                for x in 0..w {
                    let (dx, dy) = (x as f32 + 0.5 - c[0], y as f32 + 0.5 - c[1]);
                    let (u, v) = (cos * dx + sin * dy, -sin * dx + cos * dy);
                    if u.abs() <= s[0] / 2.0 && v.abs() <= s[1] / 2.0 {
                        m[y * w + x] = 0.9;
                    }
                }
            }
        }
        m
    }

    #[test]
    fn finds_level_and_slanted_lines_and_grows_them() {
        let m = map(400, 300, &[([200.0, 50.0], [300.0, 10.0], 0.0), ([200.0, 180.0], [300.0, 10.0], 8.0)]);
        let found = find(&m, 400, 300, TH);
        assert_eq!(found.len(), 2, "{found:?}");
        for (b, deg) in found.iter().zip([0.0f32, 8.0]) {
            assert!((b.angle.to_degrees() - deg).abs() < 0.3, "{b:?}");
            // Grown by 1.4 × area / perimeter ≈ 6.8 on every side.
            assert!((b.size[1] - 23.6).abs() < 2.5 && (b.size[0] - 313.6).abs() < 3.0, "{b:?}");
            assert!((b.center[0] - 200.0).abs() < 1.0, "{b:?}");
        }
        // The ends of the slanted line lie along it.
        let slanted = found[1];
        let (l, r) = (slanted.at(0.0, slanted.size[1] / 2.0), slanted.at(slanted.size[0], slanted.size[1] / 2.0));
        assert!(((r[1] - l[1]) / (r[0] - l[0])).atan().to_degrees() - 8.0 < 0.3, "{l:?} {r:?}");
    }

    #[test]
    fn specks_unlikely_groups_and_bad_maps_give_no_lines() {
        assert!(find(&map(100, 100, &[([50.0, 50.0], [2.0, 2.0], 0.0)]), 100, 100, TH).is_empty(), "a speck");
        let faint: Vec<f32> = map(100, 100, &[([50.0, 50.0], [60.0, 10.0], 0.0)]).iter().map(|v| v * 0.4).collect();
        assert!(find(&faint, 100, 100, TH).is_empty(), "likely enough per pixel, not as a line");
        assert!(find(&[], 0, 0, TH).is_empty());
        assert!(find(&[0.9; 7], 2, 4, TH).is_empty(), "a map of another size");
        assert!(find(&[f32::NAN; 400], 20, 20, TH).is_empty());
        // A page that is one blob is one box, not a crash.
        assert_eq!(find(&[1.0; 10_000], 100, 100, TH).len(), 1);
    }

    fn column(x: f32, y: f32, h: f32) -> LineBox {
        LineBox { center: [x, y + h / 2.0], size: [h, 20.0], angle: std::f32::consts::FRAC_PI_2 }
    }

    /// Columns running down the page are found, however short on such a page, and read from right
    /// to left, one block below the other.
    #[test]
    fn a_page_in_columns_is_read_from_right_to_left() {
        let m = map(300, 400, &[([60.0, 150.0], [10.0, 200.0], 0.0), ([100.0, 150.0], [10.0, 200.0], 3.0), ([140.0, 62.0], [10.0, 24.0], 0.0)]);
        let mut found = find(&m, 300, 400, TH);
        assert_eq!(found.iter().filter(|b| b.is_column()).count(), 2, "{found:?}");
        stand_up(&mut found);
        assert!(found.iter().all(LineBox::is_column), "{found:?}");
        let order: Vec<f32> = reading_order(&found).iter().map(|i| found[*i].center[0].round()).collect();
        assert_eq!(order, [140.0, 100.0, 60.0]);
        // The text runs down, its tops to the right.
        let b = found[0];
        assert!(b.at(0.0, 0.0)[1] < b.at(b.size[0], 0.0)[1] && b.at(0.0, 0.0)[0] > b.at(0.0, b.size[1])[0]);
        // Two blocks of three columns, one above the other.
        let blocks: Vec<LineBox> =
            [(100.0, 300.0), (160.0, 20.0), (160.0, 300.0), (100.0, 20.0), (130.0, 300.0), (130.0, 20.0)].map(|(x, y)| column(x, y, 200.0)).to_vec();
        assert_eq!(reading_order(&blocks), [1, 5, 3, 2, 4, 0]);
        // On a page of lines a tall box stays as it is.
        let mut page = vec![at(0.0, 0.0, 300.0), LineBox { center: [50.0, 80.0], size: [20.0, 60.0], angle: 0.0 }];
        stand_up(&mut page);
        assert!(!page[1].is_column());
    }

    fn at(x: f32, y: f32, w: f32) -> LineBox {
        LineBox { center: [x + w / 2.0, y + 10.0], size: [w, 20.0], angle: 0.0 }
    }

    #[test]
    fn columns_of_prose_are_read_one_after_the_other() {
        // A heading over two columns of four lines, given out of order.
        let mut boxes = vec![at(50.0, 10.0, 700.0)];
        for i in 0..4 {
            boxes.push(at(420.0, 80.0 + i as f32 * 28.0, 330.0));
            boxes.push(at(50.0, 80.0 + i as f32 * 28.0, 330.0));
        }
        assert_eq!(reading_order(&boxes), [0, 2, 4, 6, 8, 1, 3, 5, 7]);
    }

    #[test]
    fn the_cells_of_a_table_are_read_row_by_row() {
        let mut boxes = Vec::new();
        for i in 0..4 {
            for (x, w) in [(300.0, 60.0), (50.0, 120.0), (500.0, 60.0)] {
                // The cells of a row are a little uneven.
                boxes.push(at(x, 80.0 + i as f32 * 28.0 + if x == 300.0 { 3.0 } else { 0.0 }, w));
            }
        }
        assert_eq!(reading_order(&boxes), [1, 0, 2, 4, 3, 5, 7, 6, 8, 10, 9, 11]);
    }

    #[test]
    fn every_box_is_read_once() {
        assert!(reading_order(&[]).is_empty());
        let nan = LineBox { center: [f32::NAN, 1.0], size: [10.0, f32::NAN], angle: 0.0 };
        let mut o = reading_order(&[at(0.0, 0.0, 10.0), nan, at(0.0, 0.0, 10.0), nan]);
        o.sort_unstable();
        assert_eq!(o, [0, 1, 2, 3]);
    }
}
