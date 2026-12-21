//! Right-to-left text in the inline text editor (Edit text), laid out in display order.
//!
//! egui lays a text field out in logical order and its galley does not keep one glyph per
//! character for right-to-left script (a shaped Hebrew word comes back as its glyphs reversed
//! plus empty ones), so neither the words' order nor the caret can come from it. Here each
//! wrapped line is put in display order by UAX #9 (through `unicode-bidi`), its direction taken
//! as the rewrite takes it (more right-to-left letters than left-to-right ones, as
//! `cleonpdf_edit::bidi` writes lines back), each run laid out on its own (so egui still shapes
//! it), and every character cluster given its span on the line from its own advance. The
//! caret, clicks and the selection work on those spans: the caret sits at the leading edge of
//! the character after it (the right edge of a right-to-left one).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use egui::{Pos2, Rect, Vec2};
use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};

/// Most characters laid out (and clusters measured) per editor: more is drawn as typed text
/// without reordering. Keeps one paste of a book from costing a frame per character.
const MAX_CHARS: usize = 20_000;

/// Whether `c` is a right-to-left letter (Hebrew, Arabic and the rest of the right-to-left
/// blocks).
pub(crate) fn is_rtl(c: char) -> bool {
    matches!(bidi_class(c), BidiClass::R | BidiClass::AL)
}

/// Whether `text` needs this layout: it holds right-to-left script.
pub(crate) fn has_rtl(text: &str) -> bool {
    text.chars().take(MAX_CHARS).any(is_rtl)
}

/// Whether `text` reads right to left as a whole: more right-to-left letters than left-to-right
/// ones, as the rewrite decides it (`cleonpdf_edit::bidi`), so the draft and the page agree.
pub(crate) fn rtl_base(text: &str) -> bool {
    let (mut r, mut l) = (0usize, 0usize);
    for c in text.chars().take(MAX_CHARS) {
        match bidi_class(c) {
            BidiClass::R | BidiClass::AL => r = r.saturating_add(1),
            BidiClass::L => l = l.saturating_add(1),
            _ => {}
        }
    }
    r > l
}

/// `text` with each right-to-left letter and each mark replaced by `x`: one glyph per character
/// when egui lays it out, for the invisible text field that counts characters by glyphs.
pub(crate) fn field_stand_in(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.chars().any(|c| is_rtl(c) || is_mark(c)) {
        return std::borrow::Cow::Borrowed(text);
    }
    std::borrow::Cow::Owned(text.chars().map(|c| if is_rtl(c) || is_mark(c) { 'x' } else { c }).collect())
}

fn is_mark(c: char) -> bool {
    matches!(bidi_class(c), BidiClass::NSM) || matches!(c, '\u{200C}' | '\u{200D}')
}

/// One character cluster (a letter and the marks on it) on its line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cluster {
    /// Its characters, as indices into the whole text.
    pub chars: Range<usize>,
    /// Its span on the line, from the layout's left edge.
    pub x: Range<f32>,
    pub rtl: bool,
}

/// One run of one direction, as drawn.
#[derive(Clone)]
pub(crate) struct Run {
    pub galley: Arc<egui::Galley>,
    /// Where it starts on the line, from the layout's left edge.
    pub x: f32,
}

/// One wrapped line.
#[derive(Clone)]
pub(crate) struct Row {
    /// Its characters, as indices into the whole text, with the spaces it broke at (not the
    /// line break).
    pub chars: Range<usize>,
    pub top: f32,
    pub height: f32,
    /// Its clusters in logical order.
    pub clusters: Vec<Cluster>,
    pub runs: Vec<Run>,
    /// Where an empty line's caret sits.
    pub empty_x: f32,
    /// How wide its text is.
    pub width: f32,
}

/// The editor's text laid out in display order.
#[derive(Clone)]
pub(crate) struct Layout {
    pub rows: Vec<Row>,
    pub size: Vec2,
    pub chars: usize,
}

/// Lay out `text` in display order, wrapped at `width` (unwrapped when not finite), in
/// `format`'s font. The paragraph sits against the right edge of `width` when `right` (a
/// right-to-left paragraph), else the left.
pub(crate) fn layout(ctx: &egui::Context, text: &str, format: &egui::TextFormat, width: f32, right: bool) -> Layout {
    let mut advances: HashMap<String, f32> = HashMap::new();
    let mut measure = |s: &str| -> f32 {
        if let Some(w) = advances.get(s) {
            return *w;
        }
        let width_of = |s: &str| {
            let mut job = egui::text::LayoutJob::single_section(s.to_owned(), format.clone());
            job.wrap.max_width = f32::INFINITY;
            ctx.fonts_mut(|f| f.layout_job(job)).size().x
        };
        // A galley's width leaves out trailing spaces: measure them between two letters.
        let w = if s.chars().all(char::is_whitespace) { width_of(&format!("x{s}x")) - width_of("xx") } else { width_of(s) };
        let w = if w.is_finite() { w.max(0.0) } else { 0.0 };
        advances.insert(s.to_owned(), w);
        w
    };
    let height = {
        let job = egui::text::LayoutJob::single_section(" ".to_owned(), format.clone());
        ctx.fonts_mut(|f| f.layout_job(job)).size().y.max(1.0)
    };
    let limit = if width.is_finite() && width > 0.0 { width } else { f32::INFINITY };
    // Character index of each byte offset's character, for the ranges unicode-bidi gives in
    // bytes.
    let text = cap(text);
    let chars = text.chars().count();
    let mut rows = Vec::new();
    let mut para_start = 0usize; // bytes
    let mut top = 0.0f32;
    for para in text.split('\n') {
        let base = byte_to_char(text, para_start);
        let lines = break_lines(para, &mut |s| measure(s) <= limit);
        for (i, line) in lines.iter().enumerate() {
            // A line owns the spaces after it, up to the next line (or the paragraph's end).
            let end = lines.get(i + 1).map_or(para.len(), |next| next.start);
            let owned = line.start..end;
            let row = lay_row(ctx, para, base, line.clone(), owned, format, &mut measure, limit, right, top, height);
            top += height;
            rows.push(row);
        }
        para_start = para_start.saturating_add(para.len()).saturating_add(1);
    }
    let content = rows.iter().map(|r| r.width).fold(0.0f32, f32::max);
    let w = if limit.is_finite() { limit } else { content };
    // Unwrapped and right-aligned has no right edge to align to: the widest line is it.
    if !limit.is_finite() && right {
        for row in &mut rows {
            let shift = (w - row.width).max(0.0);
            shift_row(row, shift);
            if row.clusters.is_empty() {
                row.empty_x = w;
            }
        }
    }
    Layout { size: egui::vec2(w.max(1.0), top.max(height)), rows, chars }
}

fn cap(text: &str) -> &str {
    match text.char_indices().nth(MAX_CHARS) {
        Some((at, _)) => text.get(..at).unwrap_or(text),
        None => text,
    }
}

fn byte_to_char(text: &str, byte: usize) -> usize {
    text.get(..byte).map_or(0, |s| s.chars().count())
}

fn shift_row(row: &mut Row, by: f32) {
    for c in &mut row.clusters {
        c.x = c.x.start + by..c.x.end + by;
    }
    for r in &mut row.runs {
        r.x += by;
    }
    row.empty_x += by;
}

/// The lines (byte ranges of `para`) it breaks into at spaces, and between Chinese or Japanese
/// characters where the Japanese line-breaking rules allow, each as long as `fits` allows; a word
/// too long for a line is split between clusters. At least one line.
fn break_lines(para: &str, fits: &mut impl FnMut(&str) -> bool) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut start = None;
    for (at, c) in para.char_indices() {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                words.push(s..at);
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
    }
    if let Some(s) = start {
        words.push(s..para.len());
    }
    // Chinese and Japanese also break between characters, where the Japanese line-breaking rules
    // allow, as the written paragraph does (`cleonpdf_fonts::kinsoku::split_wide`).
    let words: Vec<Range<usize>> = words
        .into_iter()
        .flat_map(|word| {
            let mut at = word.start;
            cleonpdf_fonts::kinsoku::split_wide(para.get(word.clone()).unwrap_or_default())
                .into_iter()
                .map(|piece| {
                    let range = at..at.saturating_add(piece.len());
                    at = range.end;
                    range
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let mut lines: Vec<Range<usize>> = Vec::new();
    let mut current: Option<Range<usize>> = None;
    for word in words {
        if let Some(line) = current.as_mut() {
            if fits(para.get(line.start..word.end).unwrap_or_default()) {
                line.end = word.end;
                continue;
            }
            lines.push(line.clone());
        }
        let mut from = word.start;
        loop {
            let piece = para.get(from..word.end).unwrap_or_default();
            let mut end = word.end;
            for (i, (at, c)) in piece.char_indices().enumerate() {
                let next = from + at + c.len_utf8();
                if i > 0 && !is_mark(c) && !fits(para.get(from..next).unwrap_or_default()) {
                    end = from + at;
                    break;
                }
            }
            if end >= word.end || end <= from {
                current = Some(from..word.end);
                break;
            }
            lines.push(from..end);
            from = end;
        }
    }
    lines.push(current.unwrap_or(0..0));
    // The first line starts at the paragraph's start, so leading spaces belong to it.
    if let Some(first) = lines.first_mut() {
        first.start = 0;
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn lay_row(
    ctx: &egui::Context,
    para: &str,
    base: usize,
    line: Range<usize>,
    owned: Range<usize>,
    format: &egui::TextFormat,
    measure: &mut impl FnMut(&str) -> f32,
    limit: f32,
    right: bool,
    top: f32,
    height: f32,
) -> Row {
    let chars = base + byte_to_char(para, owned.start)..base + byte_to_char(para, owned.end);
    let text = para.get(line.clone()).unwrap_or_default();
    let empty = Row {
        chars: chars.clone(),
        top,
        height,
        clusters: Vec::new(),
        runs: Vec::new(),
        empty_x: if right && limit.is_finite() { limit } else { 0.0 },
        width: 0.0,
    };
    if text.is_empty() {
        return empty;
    }
    let level = if rtl_base(text) { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(text, Some(level));
    let Some(paragraph) = info.paragraphs.first() else { return empty };
    let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
    let first_char = base + byte_to_char(para, line.start);
    let mut x = 0.0f32;
    let mut clusters = Vec::new();
    let mut drawn = Vec::new();
    for run in runs {
        let rtl = levels.get(run.start).is_some_and(|l| l.is_rtl());
        let Some(piece) = text.get(run.clone()) else { continue };
        // The run's clusters, in logical order, with their own advances.
        let mut members: Vec<(Range<usize>, f32)> = Vec::new();
        let mut at_char = first_char + byte_to_char(text, run.start);
        let mut cluster = String::new();
        let mut cluster_start = at_char;
        for c in piece.chars() {
            if !cluster.is_empty() && !is_mark(c) {
                members.push((cluster_start..at_char, measure(&cluster)));
                cluster.clear();
                cluster_start = at_char;
            }
            cluster.push(c);
            at_char += 1;
        }
        if !cluster.is_empty() {
            members.push((cluster_start..at_char, measure(&cluster)));
        }
        // Drawn as one piece so egui shapes it (joins Arabic letters); the clusters share its
        // width in proportion to their own advances.
        let mut job = egui::text::LayoutJob::single_section(piece.to_owned(), format.clone());
        job.wrap.max_width = f32::INFINITY;
        let galley = ctx.fonts_mut(|f| f.layout_job(job));
        let sum: f32 = members.iter().map(|(_, w)| *w).sum();
        // Spaces at a run's ends don't count in its galley's width; their own measure does.
        let width = if piece.starts_with(char::is_whitespace) || piece.ends_with(char::is_whitespace) { sum } else { galley.size().x };
        let k = if sum > 0.0 && width.is_finite() && width > 0.0 { width / sum } else { 1.0 };
        let run_width = if sum > 0.0 { sum * k } else { width.max(0.0) };
        let mut along = 0.0f32;
        for (range, w) in members {
            let w = w * k;
            let span = if rtl { x + run_width - along - w..x + run_width - along } else { x + along..x + along + w };
            clusters.push(Cluster { chars: range, x: span, rtl });
            along += w;
        }
        drawn.push(Run { galley, x });
        x += run_width;
    }
    clusters.sort_by_key(|c| c.chars.start);
    let mut row = Row { chars, top, height, clusters, runs: drawn, empty_x: empty.empty_x, width: x };
    if right && limit.is_finite() {
        shift_row(&mut row, (limit - x).max(0.0));
    }
    row
}

impl Layout {
    /// The row a caret at character `index` is on: the one whose characters hold it, else the
    /// one it ends (the end of a line before a line break, or of the text).
    fn row_of(&self, index: usize) -> Option<&Row> {
        self.rows.iter().find(|r| r.chars.contains(&index)).or_else(|| self.rows.iter().rev().find(|r| r.chars.end == index)).or(self.rows.last())
    }

    /// The caret before character `index`, as a line from the row's top to its bottom: at the
    /// leading edge of that character (its right edge when it is right to left), or after the
    /// row's last character.
    pub(crate) fn caret(&self, index: usize) -> [Pos2; 2] {
        let Some(row) = self.row_of(index) else { return [Pos2::ZERO, Pos2::new(0.0, 1.0)] };
        let x = if let Some(c) = row.clusters.iter().find(|c| c.chars.start == index) {
            if c.rtl { c.x.end } else { c.x.start }
        } else if let Some(c) = row.clusters.iter().find(|c| c.chars.contains(&index)) {
            // Inside a cluster (between a letter and its mark): its leading edge.
            if c.rtl { c.x.end } else { c.x.start }
        } else if let Some(c) = row.clusters.iter().rev().find(|c| c.chars.end <= index) {
            // After the last character of the row (or the spaces it broke at).
            if c.rtl { c.x.start } else { c.x.end }
        } else {
            row.empty_x
        };
        [Pos2::new(x, row.top), Pos2::new(x, row.top + row.height)]
    }

    /// The character index a click at `p` (from the layout's top left) puts the caret at.
    pub(crate) fn index_at(&self, p: Pos2) -> usize {
        let Some(row) = self.rows.iter().find(|r| p.y < r.top + r.height).or(self.rows.last()) else { return 0 };
        if row.clusters.is_empty() {
            return row.chars.start;
        }
        if let Some(c) = row.clusters.iter().find(|c| c.x.contains(&p.x)) {
            let first_half = p.x < (c.x.start + c.x.end) / 2.0;
            return if first_half != c.rtl { c.chars.start } else { c.chars.end };
        }
        let left = row.clusters.iter().min_by(|a, b| a.x.start.total_cmp(&b.x.start));
        let right = row.clusters.iter().max_by(|a, b| a.x.end.total_cmp(&b.x.end));
        match (left, right) {
            (Some(l), _) if p.x < l.x.start => {
                if l.rtl {
                    // Left of the visual end of a right-to-left row: its end.
                    row.chars.end.min(self.chars)
                } else {
                    l.chars.start
                }
            }
            (_, Some(r)) => {
                if r.rtl {
                    r.chars.start
                } else {
                    row.chars.end.min(self.chars)
                }
            }
            _ => row.chars.start,
        }
    }

    /// The selection of characters `range`, one rectangle per stretch of adjacent selected
    /// clusters on a row.
    pub(crate) fn selection(&self, range: Range<usize>) -> Vec<Rect> {
        let mut out = Vec::new();
        if range.is_empty() {
            return out;
        }
        for row in &self.rows {
            let mut spans: Vec<Range<f32>> =
                row.clusters.iter().filter(|c| c.chars.start < range.end && c.chars.end > range.start).map(|c| c.x.clone()).collect();
            spans.sort_by(|a, b| a.start.total_cmp(&b.start));
            let mut merged: Vec<Range<f32>> = Vec::new();
            for s in spans {
                match merged.last_mut() {
                    Some(last) if s.start <= last.end + 0.5 => last.end = last.end.max(s.end),
                    _ => merged.push(s),
                }
            }
            out.extend(merged.into_iter().map(|s| Rect::from_min_max(Pos2::new(s.start, row.top), Pos2::new(s.end, row.top + row.height))));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_layout(text: &str, width: f32, check: impl FnOnce(&Layout)) {
        let ctx = egui::Context::default();
        let mut laid = None;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let format = egui::TextFormat { font_id: egui::FontId::monospace(10.0), ..Default::default() };
            laid = Some(layout(ui.ctx(), text, &format, width, rtl_base(text)));
        });
        out.textures_delta.clear();
        check(&laid.expect("laid out"));
    }

    /// The characters of `text` in the order they are shown, left to right.
    fn shown(text: &str, l: &Layout) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        l.rows
            .iter()
            .map(|r| {
                let mut c = r.clusters.clone();
                c.sort_by(|a, b| a.x.start.total_cmp(&b.x.start));
                c.iter().flat_map(|c| c.chars.clone()).filter_map(|i| chars.get(i)).collect()
            })
            .collect()
    }

    #[test]
    fn right_to_left_words_are_shown_in_display_order() {
        // Logical "abc ABCD EFG 12" with Hebrew words: the line reads right to left (more Hebrew
        // letters), so abc goes right, the Hebrew words read from the right, the number stays
        // left to right.
        let text = "abc שלום עולם 12";
        with_layout(text, f32::INFINITY, |l| {
            assert_eq!(shown(text, l), ["12 םלוע םולש abc"]);
        });
        // A mostly Latin line keeps left to right, the Hebrew word reversed in place.
        let text = "see שלום here";
        with_layout(text, f32::INFINITY, |l| assert_eq!(shown(text, l), ["see םולש here"]));
        // Spaces between runs keep their width: nothing overlaps and nothing touches across a
        // space.
        let text = "abc שלום";
        with_layout(text, f32::INFINITY, |l| {
            let mut c = l.rows[0].clusters.clone();
            c.sort_by(|a, b| a.x.start.total_cmp(&b.x.start));
            for pair in c.windows(2) {
                assert!(pair[1].x.start >= pair[0].x.end - 0.01, "{c:?}");
            }
            let space = c.iter().find(|c| c.chars == (3..4)).expect("the space is a cluster");
            assert!(space.x.end - space.x.start > 1.0, "the space has a width: {space:?}");
        });
    }

    #[test]
    fn the_caret_and_clicks_follow_the_shown_order() {
        let text = "שלום";
        with_layout(text, f32::INFINITY, |l| {
            // The caret before the first letter is at the right edge of the word, after the
            // last at its left edge.
            let start = l.caret(0)[0].x;
            let end = l.caret(4)[0].x;
            assert!(start > end, "start {start} is right of end {end}");
            assert!((end - 0.0).abs() < 0.01);
            // A click near the right edge is the start, near the left the end.
            assert_eq!(l.index_at(Pos2::new(start - 1.0, 5.0)), 0);
            assert_eq!(l.index_at(Pos2::new(end + 1.0, 5.0)), 4);
            assert_eq!(l.index_at(Pos2::new(-50.0, 5.0)), 4, "left of a right-to-left line is its end");
            assert_eq!(l.index_at(Pos2::new(500.0, 5.0)), 0);
            // Selecting the first letter selects the rightmost glyph.
            let sel = l.selection(0..1);
            assert_eq!(sel.len(), 1);
            assert!((sel[0].right() - start).abs() < 0.01, "{sel:?}");
            for i in 0..=4 {
                let x = l.caret(i)[0].x;
                assert_eq!(l.index_at(Pos2::new(x + if i == 4 { 0.5 } else { -0.5 }, 5.0)), i, "the caret at {i} is clicked back");
            }
        });
    }

    /// A horizontal Japanese line in the editor breaks where the written paragraph does: between
    /// characters, never before a full stop or small kana or after an opening bracket.
    #[test]
    fn horizontal_japanese_lines_break_where_the_rules_allow() {
        let lines = |para: &str, n: usize| -> Vec<String> {
            break_lines(para, &mut |s: &str| s.chars().count() <= n).into_iter().map(|r| para.get(r).unwrap_or_default().to_owned()).collect()
        };
        assert_eq!(lines("日本語の文章です。", 4), ["日本語の", "文章で", "す。"]);
        assert_eq!(lines("これは「本」です", 4), ["これは", "「本」で", "す"]);
        assert_eq!(lines("ちょっとまって", 3), ["ちょっ", "とまっ", "て"]);
        assert_eq!(lines("Hello world", 5), ["Hello", "world"], "a Latin line still breaks at the space");
    }

    #[test]
    fn mixed_lines_wrap_and_marks_stay_on_their_letter() {
        let text = "שָׁלוֹם abc";
        with_layout(text, f32::INFINITY, |l| {
            let r = &l.rows[0];
            // ש with two marks is one cluster.
            assert_eq!(r.clusters[0].chars, 0..3);
            assert!(r.clusters.iter().all(|c| c.x.end >= c.x.start));
        });
        let text = "אחת שתיים שלוש ארבע\nfive";
        with_layout(text, 60.0, |l| {
            assert!(l.rows.len() >= 3, "wrapped and a line break: {}", l.rows.len());
            let last = l.rows.last().unwrap();
            assert_eq!(last.chars, 20..24, "the last line is 'five'");
            // Every character is on exactly one row (the line break on none).
            let covered: usize = l.rows.iter().map(|r| r.chars.len()).sum();
            assert_eq!(covered, text.chars().count() - 1);
            // The right-to-left paragraph's lines sit against the right edge.
            let first = &l.rows[0];
            let right = first.clusters.iter().map(|c| c.x.end).fold(0.0f32, f32::max);
            assert!((right - 60.0).abs() < 0.5 || right <= 60.0, "{right}");
        });
        // Wrapped right to left: the right end of the first line is the start, the left end of
        // the last line is the end.
        let text = "שלום עולם";
        with_layout(text, 30.0, |l| {
            assert_eq!(l.rows.len(), 2);
            assert_eq!(l.index_at(Pos2::new(28.0, 2.0)), 0);
            let last = &l.rows[1];
            assert_eq!(l.index_at(Pos2::new(0.5, last.top + 2.0)), 9);
        });
        with_layout("", 100.0, |l| {
            assert_eq!(l.rows.len(), 1);
            assert_eq!(l.index_at(Pos2::new(3.0, 3.0)), 0);
            let _ = l.caret(0);
        });
    }
}

/// What a character is drawn as in a vertical column: the Unicode vertical presentation form of
/// the punctuation that turns or moves in vertical writing (as a vertical font's `vert` forms do
/// in the PDF), else itself.
fn vertical_form(c: char) -> char {
    match c {
        '。' => '︒',
        '、' => '︑',
        '，' => '︐',
        '「' => '﹁',
        '」' => '﹂',
        '『' => '﹃',
        '』' => '﹄',
        '（' | '(' => '︵',
        '）' | ')' => '︶',
        '【' => '︻',
        '】' => '︼',
        '〔' => '︹',
        '〕' => '︺',
        'ー' | '—' | '―' => '︱',
        '…' => '︙',
        _ => c,
    }
}

/// One character in a vertical column.
#[derive(Clone)]
pub(crate) struct Cell {
    /// Its characters (a letter and the marks on it), as indices into the whole text.
    pub chars: Range<usize>,
    /// Its place, from the layout's top left.
    pub rect: Rect,
    pub galley: Arc<egui::Galley>,
}

/// Text written top to bottom, in columns from right to left: each character upright in a cell an
/// em tall, centred in its column.
#[derive(Clone)]
pub(crate) struct Columns {
    /// Each column's characters (with the line break that ends it, if any) and its cells.
    pub columns: Vec<(Range<usize>, Rect, Vec<Cell>)>,
    pub size: Vec2,
}

/// A column's characters and its cells (characters, top, galley), before it is placed.
type LaidColumn = (Range<usize>, Vec<(Range<usize>, f32, Arc<egui::Galley>)>);

/// Lay `text` out in columns `length` long (a full column breaks where the Japanese line-breaking
/// rules allow, as the writer breaks it, and at a line break), `pitch` apart, the first against
/// the right edge of a box at least `min_width` wide.
pub(crate) fn columns(ctx: &egui::Context, text: &str, format: &egui::TextFormat, length: f32, pitch: f32, min_width: f32) -> Columns {
    let text = cap(text);
    let em = format.font_id.size.max(1.0);
    let length = if length.is_finite() { length.max(em) } else { em };
    let pitch = if pitch.is_finite() && pitch > 0.0 { pitch } else { em * 1.5 };
    let mut galleys: HashMap<char, Arc<egui::Galley>> = HashMap::new();
    let mut galley = |c: char| {
        galleys
            .entry(c)
            .or_insert_with(|| {
                let job = egui::text::LayoutJob::single_section(vertical_form(c).to_string(), format.clone());
                ctx.fonts_mut(|f| f.layout_job(job))
            })
            .clone()
    };
    // Cells by column, before the columns are placed from the right.
    let mut laid: Vec<LaidColumn> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut start = 0usize;
    let mut cells = Vec::new();
    let mut y = 0.0f32;
    let mut i = 0usize;
    while i < chars.len() {
        let Some(&c) = chars.get(i) else { break };
        if c == '\n' {
            laid.push((start..i + 1, std::mem::take(&mut cells)));
            start = i + 1;
            y = 0.0;
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while chars.get(end).is_some_and(|m| is_mark(*m)) {
            end += 1;
        }
        while !cells.is_empty() && y + em > length + 0.01 {
            // Break where the Japanese line-breaking rules allow, as the writer does
            // (`cleonpdf_fonts::kinsoku`): the cells from there on start the next column, which
            // is checked again (what was pushed out may fill it).
            let at = cleonpdf_fonts::kinsoku::break_before(0, cells.len(), |k| {
                let before = k.checked_sub(1).and_then(|p| cells.get(p)).and_then(|(r, _, _)| chars.get(r.end.checked_sub(1)?));
                let after = match cells.get(k) {
                    Some((r, _, _)) => chars.get(r.start),
                    None => Some(&c),
                };
                matches!((before, after), (Some(b), Some(a)) if cleonpdf_fonts::kinsoku::may_break(*b, *a))
            });
            let rest = if at < cells.len() { cells.split_off(at) } else { Vec::new() };
            let next = rest.first().map_or(i, |(r, _, _)| r.start);
            laid.push((start..next, std::mem::replace(&mut cells, rest)));
            start = next;
            for (n, cell) in cells.iter_mut().enumerate() {
                cell.1 = n as f32 * em;
            }
            y = cells.len() as f32 * em;
        }
        cells.push((i..end, y, galley(c)));
        y += em;
        i = end;
    }
    laid.push((start..chars.len(), cells));
    let count = laid.len().max(1);
    let width = (pitch * (count - 1) as f32 + em).max(min_width);
    let tallest = laid.iter().map(|(_, cells)| cells.len() as f32 * em).fold(em, f32::max);
    let columns = laid
        .into_iter()
        .enumerate()
        .map(|(n, (range, cells))| {
            let right = width - pitch * n as f32 - (pitch - em).max(0.0) / 2.0;
            let left = right - em;
            let bounds = Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(right, tallest));
            let cells = cells
                .into_iter()
                .map(|(chars, top, galley)| Cell { chars, rect: Rect::from_min_size(Pos2::new(left, top), Vec2::splat(em)), galley })
                .collect();
            (range, bounds, cells)
        })
        .collect();
    Columns { columns, size: egui::vec2(width, tallest) }
}

impl Columns {
    /// The caret before character `index`: a line across its column at the top of that character,
    /// or under the column's last one.
    pub(crate) fn caret(&self, index: usize) -> [Pos2; 2] {
        let column = self
            .columns
            .iter()
            .find(|(range, _, cells)| cells.iter().any(|c| c.chars.contains(&index)) || (range.start <= index && index < range.end))
            .or_else(|| self.columns.iter().rev().find(|(range, _, _)| range.end == index))
            .or(self.columns.last());
        let Some((_, bounds, cells)) = column else { return [Pos2::ZERO, Pos2::new(1.0, 0.0)] };
        let y = match cells.iter().find(|c| c.chars.contains(&index)) {
            Some(c) => c.rect.top(),
            None => cells.last().map_or(0.0, |c| c.rect.bottom()),
        };
        [Pos2::new(bounds.left(), y), Pos2::new(bounds.right(), y)]
    }

    /// The character index a click at `p` (from the layout's top left) puts the caret at.
    pub(crate) fn index_at(&self, p: Pos2) -> usize {
        // The nearest column across.
        let Some((range, _, cells)) = self.columns.iter().min_by(|a, b| (a.1.center().x - p.x).abs().total_cmp(&(b.1.center().x - p.x).abs())) else {
            return 0;
        };
        match cells.iter().find(|c| p.y < c.rect.bottom()) {
            Some(c) if p.y < c.rect.center().y => c.chars.start,
            Some(c) => c.chars.end,
            // Below the column: its end, before the line break that ends it.
            None => cells.last().map_or(range.start, |c| c.chars.end),
        }
    }

    /// The selection of characters `range`: one rectangle per column.
    pub(crate) fn selection(&self, range: Range<usize>) -> Vec<Rect> {
        if range.is_empty() {
            return Vec::new();
        }
        self.columns
            .iter()
            .filter_map(|(_, _, cells)| {
                let picked: Vec<Rect> = cells.iter().filter(|c| c.chars.start < range.end && c.chars.end > range.start).map(|c| c.rect).collect();
                picked.into_iter().reduce(|a, b| a.union(b))
            })
            .collect()
    }
}

#[cfg(test)]
mod vertical_tests {
    use super::*;

    fn with_columns(text: &str, length: f32, check: impl FnOnce(&Columns)) {
        let ctx = egui::Context::default();
        let mut laid = None;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let format = egui::TextFormat { font_id: egui::FontId::monospace(10.0), ..Default::default() };
            laid = Some(columns(ui.ctx(), text, &format, length, 15.0, 0.0));
        });
        out.textures_delta.clear();
        check(&laid.expect("laid out"));
    }

    #[test]
    fn full_columns_break_where_the_japanese_rules_allow() {
        // Three cells a column, as the writer breaks them: a full stop doesn't start a column, so
        // き goes down with it; an opening bracket doesn't end one, a small kana and a closing
        // bracket don't start one.
        with_columns("日本語縦書き。", 30.0, |l| {
            assert_eq!(l.columns.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), [0..3, 3..5, 5..7]);
            // The pushed-out cells start their column at the top.
            let tops: Vec<f32> = l.columns[2].2.iter().map(|c| c.rect.top()).collect();
            assert_eq!(tops, [0.0, 10.0]);
            assert_eq!(l.caret(5)[0].y, 0.0, "before き: the top of column three");
        });
        with_columns("あいう「えおかきゃ」", 40.0, |l| {
            assert_eq!(l.columns.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), [0..3, 3..7, 7..10]);
        });
        // Nowhere to break: broken where full, and every character still laid out once.
        with_columns("。。。。。", 20.0, |l| {
            assert_eq!(l.columns.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), [0..2, 2..4, 4..5]);
        });
    }

    #[test]
    fn columns_run_down_and_right_to_left() {
        // Three characters a column, the second column 15 to the left of the first.
        with_columns("日本語縦書き文", 30.0, |l| {
            assert_eq!(l.columns.len(), 3);
            assert_eq!(l.columns.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), [0..3, 3..6, 6..7]);
            let x = |n: usize| l.columns[n].1.center().x;
            assert!((x(0) - x(1) - 15.0).abs() < 0.01 && x(0) > x(2), "right to left");
            assert!((l.size.x - (15.0 * 2.0 + 10.0)).abs() < 0.01, "{:?}", l.size);
            // The caret before 本 is across the first column at 10 down; after the last character
            // of a column, under it.
            let [a, b] = l.caret(1);
            assert!((a.y - 10.0).abs() < 0.01 && (b.y - a.y).abs() < 0.01 && b.x > a.x, "{a:?} {b:?}");
            assert!((l.caret(7)[0].y - 10.0).abs() < 0.01, "after 文 at the top of column three");
            // Clicks: the top half of 語 is before it, the bottom half after.
            let c = l.columns[0].1.center().x;
            assert_eq!(l.index_at(Pos2::new(c, 22.0)), 2);
            assert_eq!(l.index_at(Pos2::new(c, 28.0)), 3);
            assert_eq!(l.index_at(Pos2::new(x(2), 200.0)), 7, "below the last column is the end");
            let sel = l.selection(2..5);
            assert_eq!(sel.len(), 2, "one rectangle per column: {sel:?}");
        });
        with_columns("日本\n語", 100.0, |l| {
            assert_eq!(l.columns.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), [0..3, 3..4], "a line break ends a column");
            assert_eq!(l.index_at(Pos2::new(l.columns[0].1.center().x, 90.0)), 2, "below a broken column: before its break");
        });
        with_columns("", 30.0, |l| {
            assert_eq!(l.columns.len(), 1);
            assert_eq!(l.index_at(Pos2::new(1.0, 1.0)), 0);
        });
        assert_eq!(vertical_form('。'), '︒');
    }
}
