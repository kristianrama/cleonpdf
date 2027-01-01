//! Geometry-based regions and mixed-style rewriting of existing text.

use super::*;

fn same_plane(a: &TextLine, b: &TextLine) -> bool {
    let at = Matrix(a.origin.tm).then(&Matrix(a.origin.ctm));
    let bt = Matrix(b.origin.tm).then(&Matrix(b.origin.ctm));
    a.scope == b.scope
        && [0, 2].iter().all(|axis| {
            let ax = at.0.get(*axis).copied().unwrap_or(0.0);
            let ay = at.0.get(axis + 1).copied().unwrap_or(0.0);
            let bx = bt.0.get(*axis).copied().unwrap_or(0.0);
            let by = bt.0.get(axis + 1).copied().unwrap_or(0.0);
            let al = ax.hypot(ay);
            let bl = bx.hypot(by);
            al > 0.0 && bl > 0.0 && (ax / al - bx / bl).abs() < 0.001 && (ay / al - by / bl).abs() < 0.001
        })
}

fn union(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn row_rect(row: &[usize], lines: &[TextLine]) -> Option<[f64; 4]> {
    row.iter().filter_map(|i| lines.get(*i)).map(|l| l.rect).reduce(union)
}

/// A line's extent along a baseline turned `angle` degrees (its box's corners projected onto
/// it), and where its own baseline is across that direction. For upright text these are the
/// box's left and right edges and the baseline's y, as before; for turned text the box is the
/// axis-aligned one around it, so the extent may run up to one line height long.
fn along(line: &TextLine, angle: f64) -> (f64, f64, f64) {
    if angle == 0.0 {
        return (line.rect[0], line.rect[2], line.origin.baseline);
    }
    let (sin, cos) = angle.to_radians().sin_cos();
    let [x0, y0, x1, y1] = line.rect;
    let p = [x0 * cos + y0 * sin, x1 * cos + y0 * sin, x0 * cos + y1 * sin, x1 * cos + y1 * sin];
    let lo = p.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = p.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let base = line.origin.baseline * cos - line.origin.x * sin;
    (lo, hi, base)
}

/// A row's extent along `angle` (see [`along`]).
fn row_along(row: &[usize], lines: &[TextLine], angle: f64) -> Option<(f64, f64)> {
    row.iter().filter_map(|i| lines.get(*i)).map(|l| along(l, angle)).map(|(lo, hi, _)| (lo, hi)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// The angle rows and paragraphs are measured along: 0 for upright text (within half a degree),
/// so upright layouts are compared exactly as before.
fn layout_angle(line: &TextLine) -> f64 {
    let a = line.rotation();
    if a.is_finite() && a.abs() >= 0.5 { a } else { 0.0 }
}

/// The right edge a paragraph was justified to: most of its rows, all but the last, end there
/// (a ragged paragraph, or one with a single row to go by, has none).
pub(super) fn justified_edge(block: &TextBlock, lines: &[TextLine]) -> Option<f64> {
    let rights: Vec<f64> = block.rows.iter().rev().skip(1).filter_map(|r| row_rect(r, lines).map(|rect| rect[2])).collect();
    justified_right_edge(&rights, block.rect[0])
}

/// The right edge a paragraph was justified to, from the right edges of its rows but the last
/// (`rights`) and its left edge: at least two such rows, and six in ten of them end within
/// 0.4% of the paragraph's width (at least 0.75 pt) of the rightmost. `None` for a ragged
/// paragraph, one with too few rows to go by, or edges that aren't finite. The editor rejustifies
/// rewritten paragraphs by this rule and the Word export marks them justified by it.
pub fn justified_right_edge(rights: &[f64], left: f64) -> Option<f64> {
    let right = rights.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let tolerance = ((right - left) * 0.004).max(0.75);
    if rights.len() < 2 || !right.is_finite() || !tolerance.is_finite() {
        return None;
    }
    let flush = rights.iter().filter(|r| right - **r <= tolerance).count();
    (flush.saturating_mul(10) >= rights.len().saturating_mul(6)).then_some(right)
}

pub(super) fn group_blocks(lines: &[TextLine]) -> Vec<TextBlock> {
    group_layout(lines, true)
}

/// Exporters currently represent a block with one style. Keep their style boundaries until
/// they support rich runs, while edit selection may encompass the complete visual region.
pub(super) fn group_reading_blocks(lines: &[TextLine]) -> Vec<TextBlock> {
    group_layout(lines, false)
}

/// Text-space units → user space along the baseline. It is the vertical scale ([`Origin::k`])
/// unless the text matrix stretches the glyphs, as an OCR layer fitting each word to the scan does.
fn across(line: &TextLine) -> f64 {
    let m = Matrix(line.origin.tm).then(&Matrix(line.origin.ctm)).0;
    let h = m[0].hypot(m[1]);
    if h.is_finite() && h > 1e-9 { h } else { line.origin.k }
}

/// Invisible text (rendering mode 3), as in an OCR layer over a scanned image.
fn invisible(line: &TextLine) -> bool {
    line.origin.state.render_mode == 3
}

fn same_style(a: &TextLine, b: &TextLine) -> bool {
    same_font(a, b.font.as_bytes(), b.face.as_deref())
        && a.base_font == b.base_font
        && a.bold == b.bold
        && a.italic == b.italic
        && a.color == b.color
        && (a.rotation() - b.rotation()).abs() < 0.01
        && (a.size - b.size).abs() < 0.01
}

fn group_layout(lines: &[TextLine], mixed: bool) -> Vec<TextBlock> {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let joins = rows.last().and_then(|r| r.last()).and_then(|i| lines.get(*i)).is_some_and(|prev| {
            // Measured along the run's baseline, so a turned row joins as an upright one does.
            let angle = layout_angle(prev);
            let (_, prev_hi, prev_base) = along(prev, angle);
            let (lo, _, base) = along(line, angle);
            let gap = lo - prev_hi;
            // OCR words (invisible text over a scan) join only across a word space: a wider gap
            // is a table cell or a tab stop, which a rewrite would close up.
            let scanned = !mixed || (invisible(prev) == invisible(line) && (!invisible(line) || gap < prev.size.max(line.size) * 0.6));
            scanned
                && (mixed || same_style(prev, line))
                && same_plane(prev, line)
                && (prev_base - base).abs() < prev.size.min(line.size) * 0.2
                && gap >= -prev.size.min(line.size) * 0.2
                && gap < prev.size.max(line.size) * 1.5
                // Separate same-style text objects that merely touch or overlap, with no space
                // between them, are separate labels (for example a paragraph dragged against
                // another, #594). Style runs and words separated by a space or gap still join.
                && (prev.origin.bt_op == line.origin.bt_op
                    || gap > prev.size.min(line.size) * 0.01
                    || !same_style(prev, line)
                    || prev.text.ends_with(char::is_whitespace)
                    || line.text.starts_with(char::is_whitespace))
        });
        if joins && let Some(row) = rows.last_mut() {
            row.push(i);
        } else {
            rows.push(vec![i]);
        }
    }
    let mut blocks: Vec<TextBlock> = Vec::new();
    for row in rows {
        let Some(first) = row.first().and_then(|i| lines.get(*i)) else { continue };
        let Some(rect) = row_rect(&row, lines) else { continue };
        let joins = blocks.last().is_some_and(|block| {
            let Some(prev_row) = block.rows.last() else { return false };
            let Some(prev) = prev_row.first().and_then(|i| lines.get(*i)) else { return false };
            // Rows are compared along and across the paragraph's baseline (x and y when upright).
            let angle = layout_angle(prev);
            let Some((p0, p2)) = row_along(prev_row, lines, angle) else { return false };
            let Some((r0, r2)) = row_along(&row, lines, angle) else { return false };
            let gap = along(prev, angle).2 - along(first, angle).2;
            let tol = prev.size.max(first.size).max(1.0);
            let aligned = (p0 - r0).abs() < tol || ((p0 + p2 - r0 - r2) / 2.0).abs() < tol || (p2 - r2).abs() < tol;
            // OCR lines stay apart: the scan fixes where each one is, so they never rewrap together.
            (!mixed || !(invisible(prev) || invisible(first)))
                && (mixed || same_style(prev, first))
                && same_plane(prev, first)
                && aligned
                && first.size.min(prev.size) >= first.size.max(prev.size) * 0.4
                && gap > first.size.min(prev.size) * 0.8
                && gap < first.size.max(prev.size) * 2.5
        });
        if !joins {
            blocks.push(TextBlock {
                text: String::new(),
                editor_text: String::new(),
                spans: Vec::new(),
                rect,
                base_font: first.base_font.clone(),
                size: first.size,
                bold: first.bold,
                italic: first.italic,
                color: first.color,
                rotation: first.rotation(),
                lines: Vec::new(),
                rows: Vec::new(),
                invisible: true,
                vertical: first.vertical,
            });
        }
        let Some(block) = blocks.last_mut() else { continue };
        // Whether the row before ends with a space as drawn: a line of Chinese or Japanese broken
        // at a space keeps it there (`text::wrap_words`), so the space isn't lost.
        let spaced = block.editor_text.ends_with(char::is_whitespace);
        let mut row_text = String::new();
        if !block.rows.is_empty() {
            block.editor_text.push('\n');
        }
        for &index in &row {
            let Some(line) = lines.get(index) else { continue };
            // Some producers position separate words without encoding a space.
            if let Some(prev) = block.lines.last().filter(|i| row.contains(i)).and_then(|i| lines.get(*i))
                && !row_text.ends_with(char::is_whitespace)
                && !line.text.starts_with(char::is_whitespace)
                && (line.rect[0] - prev.rect[2] > line.size * 0.12 || prev.gap_after)
            {
                row_text.push(' ');
                block.editor_text.push(' ');
            }
            let start = block.editor_text.len();
            block.editor_text.push_str(&line.text);
            block.spans.push((start..block.editor_text.len(), index));
            row_text.push_str(&line.text);
            block.invisible &= line.origin.state.render_mode == 3;
            block.lines.push(index);
        }
        let row_text = row_text.trim_matches(paragraph_separator);
        if !block.text.is_empty() {
            if block.text.ends_with('-') {
                block.text.pop();
            } else if spaced || !cleonpdf_fonts::kinsoku::joins_without_space(&block.text, row_text) {
                // A line of Chinese or Japanese broken between characters joins the next without
                // a space.
                block.text.push(' ');
            }
        }
        block.text.push_str(row_text);
        block.rect = union(block.rect, rect);
        block.rows.push(row);
    }
    blocks
}

/// Shape in the source or an explicitly registered matching full face. Never use interface fonts.
fn shape_source(
    doc: &Document,
    fonts: &Dict,
    name: &str,
    text: &str,
) -> Result<Option<(Vec<u8>, cleonpdf_fonts::source_shaping::ShapedRun, String)>, EditError> {
    if !cleonpdf_fonts::source_shaping::required(text) {
        return Ok(None);
    }
    let source =
        fonts.get(name.as_bytes()).and_then(|f| doc.dict(f)).ok_or_else(|| EditError::Invalid("the shaped text has no font resource".into()))?;
    let family = Metrics::from_dict(doc, &source).base_font;
    let mut candidates = vec![source];
    candidates.extend(
        fonts
            .iter()
            .filter_map(|(_, f)| doc.dict(f))
            .filter(|f| cleonpdf_fonts::embedding::face_key(&Metrics::from_dict(doc, f).base_font) == cleonpdf_fonts::embedding::face_key(&family)),
    );
    for font in candidates {
        if let Some(bytes) = cleonpdf_fonts::pdf::embedded_sfnt(doc, &font)
            && cleonpdf_fonts::embedding::covers(&bytes, text)
            && let Ok(shaped) = cleonpdf_fonts::source_shaping::shape(&bytes, text)
        {
            return Ok(Some((bytes, shaped, family)));
        }
    }
    Err(EditError::Invalid("complex text needs the complete source TrueType/OpenType face; load that font before editing".into()))
}

/// Rewrite visual rows while keeping the source style on each surviving character. Resource
/// names may differ between Unicode subsets of the same face; encoding searches those subsets.
/// A row shorter than this is not taken for one a producer wrapped: with so few words, how far it
/// falls short of the longest row says nothing about whether the next word would have fitted.
const MIN_WRAPPED_ROW_CHARS: usize = 16;

/// For each boundary between two rows of `block` (index `k` is row `k` to row `k + 1`): whether the
/// break is only where the words ran out of room, so the next row's first word would not have
/// fitted after the row. Producers that wrap and justify (LaTeX, Quartz, this editor) make such
/// breaks; a short row, a row ending in a hyphen or a sentence, or a paragraph that is not upright
/// is a break someone chose, and stays one. Most of a paragraph's breaks must look wrapped for any to count.
fn soft_breaks(block: &TextBlock, lines: &[TextLine]) -> Vec<bool> {
    let upright = block.rotation.abs() < 0.5;
    let right = block.rect[2];
    // Centred rows (a title) share a middle, not an edge: their ends say nothing about wrapping.
    let rects: Vec<[f64; 4]> = block.rows.iter().filter_map(|row| row_rect(row, lines)).collect();
    let middle = |r: &[f64; 4]| (r[0] + r[2]) / 2.0;
    let edge = |f: fn(&[f64; 4]) -> f64| rects.iter().map(f).fold(f64::INFINITY, f64::min);
    let lefts_vary = rects.iter().map(|r| r[0]).fold(f64::NEG_INFINITY, f64::max) - edge(|r| r[0]) > block.size * 0.3;
    if rects.len() > 1 && lefts_vary && rects.iter().all(|r| (middle(r) - middle(&rects[0])).abs() < block.size * 0.1) {
        return vec![false; block.rows.len().saturating_sub(1)];
    }
    // The baseline distance between consecutive rows: the usual one is the leading; a larger one
    // is the space between paragraphs, which a rewrap must not move into the middle of a paragraph.
    let steps: Vec<f64> = block
        .rows
        .windows(2)
        .filter_map(|pair| {
            let a = pair.first()?.first().and_then(|i| lines.get(*i))?;
            let b = pair.get(1)?.first().and_then(|i| lines.get(*i))?;
            Some((a.origin.baseline - b.origin.baseline).abs())
        })
        .collect();
    let mut sorted = steps.clone();
    sorted.sort_by(f64::total_cmp);
    let leading = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let raw: Vec<bool> = block
        .rows
        .windows(2)
        .enumerate()
        .map(|(k, pair)| {
            if steps.get(k).is_none_or(|step| !step.is_finite() || (step - leading).abs() > leading * 0.12) {
                return false;
            }
            let (Some(prev), Some(next)) = (pair.first(), pair.get(1)) else { return false };
            let (Some(prev_rect), Some(first)) = (row_rect(prev, lines), next.first().and_then(|i| lines.get(*i))) else { return false };
            let prev_text: String = prev.iter().filter_map(|i| lines.get(*i)).map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
            let text = prev_text.trim_end();
            let ends_sentence = text.ends_with(['.', '!', '?', ':', ';']);
            let word = first.text.split_whitespace().next().unwrap_or_default();
            let chars = first.text.chars().count();
            let first_width = first.rect[2] - first.rect[0];
            if !upright
                || chars == 0
                || word.is_empty()
                || !first_width.is_finite()
                || text.ends_with('-')
                || text.chars().count() < MIN_WRAPPED_ROW_CHARS
                || !text.contains(char::is_whitespace)
            {
                return false;
            }
            let word_width = first_width * word.chars().count() as f64 / chars as f64;
            let size = first.size.max(1.0);
            // Rows a producer wrapped share one size; a row in another size is another line of text.
            if prev.iter().filter_map(|i| lines.get(*i)).any(|l| (l.size - first.size).abs() > size * 0.03) {
                return false;
            }
            let remaining = right - prev_rect[2];
            // The word and the space before it did not fit (with room for measuring error); a row
            // that ends a sentence must also end flush, as a justified row does.
            remaining < word_width + size * 0.28 + size * 0.15 && (!ends_sentence || remaining < size * 0.5)
        })
        .collect();
    // One row that happens to end flush proves nothing (the longest row always does): a paragraph
    // is taken for wrapped text only when most of its row breaks look wrapped.
    if raw.iter().filter(|soft| **soft).count() * 2 > raw.len() { raw } else { vec![false; raw.len()] }
}

/// `draft` with every line break that was a soft one in `block.editor_text` and is still there
/// turned into a space, so a rewrite wraps the words again to the paragraph's width. The result is
/// the same length, so every byte range of the draft still applies.
fn soften_wrapped_breaks(block: &TextBlock, lines: &[TextLine], draft: &str) -> Option<String> {
    let soft = soft_breaks(block, lines);
    let old = block.editor_text.as_bytes();
    let new = draft.as_bytes();
    let breaks: Vec<usize> = block.editor_text.match_indices('\n').map(|(at, _)| at).collect();
    if !soft.iter().any(|s| *s) || breaks.len() != soft.len() {
        return None;
    }
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old.iter().rev().zip(new.iter().rev()).take(old.len().min(new.len()).saturating_sub(prefix)).take_while(|(a, b)| a == b).count();
    let mut bytes = new.to_vec();
    for (at, soft) in breaks.into_iter().zip(soft) {
        let kept = if at < prefix {
            Some(at)
        } else if at >= old.len().saturating_sub(suffix) {
            (at + new.len()).checked_sub(old.len())
        } else {
            None
        };
        if soft && let Some(byte) = kept.and_then(|k| bytes.get_mut(k)).filter(|b| **b == b'\n') {
            *byte = b' ';
        }
    }
    String::from_utf8(bytes).ok()
}

pub(super) fn rewrite_styled_block(
    doc: &mut Document,
    page: usize,
    block: &TextBlock,
    lines: &[TextLine],
    text: Option<&str>,
    style: &BlockStyle,
) -> Result<LineEdit, EditError> {
    let first = block.lines.first().and_then(|i| lines.get(*i)).ok_or_else(|| EditError::Invalid("the paragraph has no source runs".into()))?;
    let draft = match text {
        Some(t) if t != block.text => t,
        _ => &block.editor_text,
    };
    if draft.len() > 4_000_000 {
        return Err(EditError::Invalid("the replacement text is too large".into()));
    }
    if draft == block.editor_text && *style == BlockStyle::default() {
        return Ok(LineEdit { substituted: None });
    }
    let mut ranges: Vec<_> = style.ranges.iter().collect();
    ranges.sort_by_key(|r| r.range.start);
    if ranges.len() > 1024
        || ranges.iter().any(|r| {
            r.range.start >= r.range.end
                || draft.get(r.range.clone()).is_none()
                || [r.size, r.char_spacing, r.scale].iter().flatten().any(|n| !n.is_finite())
                || r.size.is_some_and(|n| n <= 0.0 || n > 14400.0)
                || r.color.is_some_and(|c| c.iter().any(|n| !n.is_finite() || !(0.0..=1.0).contains(n)))
        })
        || ranges.windows(2).any(|r| r[0].range.end > r[1].range.start)
    {
        return Err(EditError::Invalid("text style ranges must be disjoint UTF-8 boundaries with finite formatting (at most 1024 ranges)".into()));
    }
    // Wrapped rows the user left alone are only where words ran out of room: wrap them again.
    let softened = soften_wrapped_breaks(block, lines, draft);
    let mut styled_lines = lines.to_vec();
    let mut styled_spans = Vec::new();
    let mut underlines = HashMap::new();
    let mut overrides = HashMap::new();
    for (span, source) in block.edited_spans(draft) {
        let mut edges = vec![span.start, span.end];
        for r in &ranges {
            for edge in [r.range.start, r.range.end] {
                if span.contains(&edge) {
                    edges.push(edge);
                }
            }
        }
        edges.sort_unstable();
        edges.dedup();
        for bounds in edges.windows(2) {
            let (Some(start), Some(end)) = (bounds.first().copied(), bounds.get(1).copied()) else { continue };
            let mut index = source;
            let selected = ranges.iter().find(|r| r.range.contains(&start)).copied();
            if selected.is_some() || style.family.is_some() || style.bold.is_some() {
                let default_range = RangeStyle {
                    range: start..end,
                    family: None,
                    resource: None,
                    size: None,
                    color: None,
                    underline: None,
                    char_spacing: None,
                    scale: None,
                };
                let r = selected.unwrap_or(&default_range);
                let mut line = lines.get(source).unwrap_or(first).clone();
                if let Some((family, bold, italic)) =
                    r.family.or(style.family).or_else(|| style.bold.map(|b| (source_family(&line.base_font), b, line.italic)))
                {
                    let base = family.base_font(bold, italic);
                    line.font = format!("PCRange{}", base.replace('-', ""));
                    line.base_font = base.to_owned();
                    line.bold = bold;
                    line.italic = italic;
                }
                if let Some(resource) = &r.resource {
                    line.font = resource.clone();
                }
                if let Some(size) = r.size {
                    line.size = size;
                }
                if let Some(color) = r.color {
                    line.color = color;
                    line.origin.state.fill = vec![Op::new("rg", color.map(Object::Real).to_vec())];
                }
                if let Some(spacing) = r.char_spacing {
                    line.origin.state.char_spacing = spacing / line.origin.k.max(1e-6);
                }
                if let Some(scale) = r.scale {
                    line.origin.state.scale = (scale / 100.0).clamp(0.1, 10.0);
                }
                index = styled_lines.len();
                styled_lines.push(line);
                if let Some(r) = selected {
                    overrides.insert(index, r);
                }
                if let Some(underline) = r.underline {
                    underlines.insert(index, underline);
                }
            }
            styled_spans.push((start..end, index));
        }
    }
    let lines = styled_lines.as_slice();
    let p = page_dict(doc, page)?;
    let mut res = p.dict.get(b"Resources").and_then(|r| doc.resolve(r).as_dict().cloned()).unwrap_or_default();
    let mut fonts = res.get(b"Font").and_then(|r| doc.resolve(r).as_dict().cloned()).unwrap_or_default();
    for line in lines.iter().filter(|line| line.font.starts_with("PCRange")) {
        let mut f = Dict::new();
        f.set(b"Type".to_vec(), Object::name("Font"));
        f.set(b"Subtype".to_vec(), Object::name("Type1"));
        f.set(b"BaseFont".to_vec(), Object::name(&line.base_font));
        f.set(b"Encoding".to_vec(), Object::name("WinAnsiEncoding"));
        fonts.set(line.font.as_bytes().to_vec(), Object::Dict(f));
    }
    let mut metrics = std::collections::BTreeMap::new();
    for (name, object) in fonts.iter().take(256) {
        if let Some(font) = doc.resolve(object).as_dict() {
            metrics.insert(String::from_utf8_lossy(name).into_owned(), Metrics::from_dict(doc, font));
        }
    }
    for index in &block.lines {
        if let Some(line) = lines.get(*index)
            && !metrics.contains_key(&line.font)
            && let Some(font) = fonts.get(line.font.as_bytes()).and_then(|f| doc.resolve(f).as_dict().cloned())
        {
            metrics.insert(line.font.clone(), Metrics::from_dict(doc, &font));
        }
    }
    if [style.size, style.line_spacing, style.char_spacing, style.scale, style.width].iter().flatten().any(|v| !v.is_finite())
        || style.color.is_some_and(|c| c.iter().any(|v| !v.is_finite()))
    {
        return Err(EditError::Invalid("the paragraph's formatting must use finite numbers".into()));
    }
    let [dx, dy] = style.offset.unwrap_or([0.0, 0.0]);
    if !dx.is_finite() || !dy.is_finite() || style.width.is_some_and(|w| !w.is_finite()) {
        return Err(EditError::Invalid("the paragraph's position and width must be finite".into()));
    }
    // A rewritten OCR line grows to the right rather than wrapping onto the scanned line below.
    let natural = if block.invisible {
        (p.crop(doc)[2] - 36.0 - (block.rect[0] + dx)).max(block.rect[2] - block.rect[0])
    } else {
        block.rect[2] - block.rect[0]
    };
    let width = style.width.unwrap_or(natural).clamp(1.0, 14_400.0);
    // Each tuple is a character, its source style and an encodable resource name.
    let mut chars = Vec::new();
    let mut substituted = None;
    let mut fallback_names: std::collections::BTreeMap<(String, char), String> = std::collections::BTreeMap::new();
    let mut full_faces: HashMap<String, String> = HashMap::new();
    for (range, index) in styled_spans {
        let source = lines.get(index).unwrap_or(first);
        let span = softened.as_deref().unwrap_or(draft).get(range).unwrap_or_default();
        // A letter the source subset has only inside a ligature glyph stays in the source font,
        // drawn with the rest of the ligature (the run is written as one string).
        let in_ligature = metrics.get(&source.font).map(|m| ligature_letters(m, span)).unwrap_or_default();
        for (at, ch) in span.chars().enumerate() {
            if ch == '\n' {
                chars.push((ch, index, source.font.clone()));
                continue;
            }
            let s = ch.to_string();
            let name = if let Some(resource) = overrides.get(&index).and_then(|r| r.resource.as_ref()).or(style.resource.as_ref()) {
                if !metrics.get(resource).is_some_and(|m| source_encodes(m, &s)) {
                    return Err(EditError::Invalid(format!("the selected font resource {resource} cannot show U+{:04X}", u32::from(ch))));
                }
                resource.clone()
            } else if in_ligature.get(at).copied().unwrap_or(false) || metrics.get(&source.font).is_some_and(|m| source_encodes(m, &s)) {
                source.font.clone()
            } else if let Some((name, _)) = metrics.iter().find(|(_, m)| {
                cleonpdf_fonts::embedding::face_key(&m.base_font) == cleonpdf_fonts::embedding::face_key(&source.base_font) && source_encodes(m, &s)
            }) {
                name.clone()
            } else if let Some(face) =
                cleonpdf_fonts::embedding::matching_faces(&source.base_font).into_iter().find(|f| cleonpdf_fonts::embedding::covers(f.bytes, &s))
            {
                let key = face.name();
                if let Some(name) = full_faces.get(&key) {
                    name.clone()
                } else {
                    let name = cleonpdf_fonts::embedding::embed(doc, &mut fonts, face.bytes, face.family).map_err(EditError::Invalid)?;
                    let font = fonts
                        .get(name.as_bytes())
                        .and_then(|f| doc.dict(f))
                        .ok_or_else(|| EditError::Invalid("the full source font could not be loaded".into()))?;
                    metrics.insert(name.clone(), Metrics::from_dict(doc, &font));
                    full_faces.insert(key, name.clone());
                    name
                }
            } else {
                let family = source_family(&source.base_font);
                if needs_type3(&s) {
                    let key = (source.base_font.rsplit('+').next().unwrap_or(&source.base_font).to_owned(), ch);
                    if let Some(name) = fallback_names.get(&key) {
                        chars.push((ch, index, name.clone()));
                        continue;
                    }
                    if fallback_names.len() >= MAX_TYPE3_GLYPHS {
                        return Err(EditError::Invalid("the replacement has too many fallback glyphs".into()));
                    }
                    let fallback = type3_font(doc, &mut fonts, &s, family, source.bold, MAX_TYPE3_GLYPHS)?;
                    let name = fallback.names.first().cloned().ok_or_else(no_japanese_font)?;
                    let dict = fonts
                        .get(name.as_bytes())
                        .and_then(|f| doc.resolve(f).as_dict().cloned())
                        .ok_or_else(|| EditError::Invalid("the fallback font could not be loaded".into()))?;
                    metrics.insert(name.clone(), Metrics::from_dict(doc, &dict));
                    substituted = Some(fallback.family.to_string());
                    fallback_names.insert(key, name.clone());
                    name
                } else {
                    let base = family.base_font(source.bold, source.italic);
                    let name = format!("PCEd{}", base.replace('-', ""));
                    let mut f = Dict::new();
                    f.set(b"Type".to_vec(), Object::name("Font"));
                    f.set(b"Subtype".to_vec(), Object::name("Type1"));
                    f.set(b"BaseFont".to_vec(), Object::name(base));
                    f.set(b"Encoding".to_vec(), Object::name("WinAnsiEncoding"));
                    metrics.entry(name.clone()).or_insert_with(|| Metrics::from_dict(doc, &f));
                    fonts.set(name.clone().into_bytes(), Object::Dict(f));
                    substituted = Some(base.to_string());
                    name
                }
            };
            chars.push((ch, index, name));
        }
    }
    let size_of = |source: &TextLine, index: usize| {
        overrides.get(&index).and_then(|r| r.size).or(style.size).unwrap_or(source.size).max(0.1) / source.origin.k.max(1e-6)
    };
    // A source run may carry TJ kerning/justification that is absent from its text state.
    // Keep its measured advance when rebuilding the run instead of making it wrap on entry.
    let mut calibration = HashMap::new();
    for (index, source) in lines.iter().enumerate() {
        if let Some(m) = metrics.get(&source.font) {
            // A word the source font cannot show (a letter outside a subset) makes the measure
            // unknown. Calibrating against a short sum would stretch the row by the missing word.
            let nominal = source_width_with(
                m,
                &source.text,
                source.origin.state.font.as_ref().map_or(1.0, |(_, s)| *s),
                source.origin.state.space_advance(source_space(doc, &fonts, m)),
                source.origin.state.char_spacing,
                source.origin.state.word_spacing,
                true,
            )
            .map(|w| w * source.origin.state.scale * across(source))
            .unwrap_or(0.0);
            let changed_face = style.resource.is_some() || overrides.get(&index).is_some_and(|r| r.family.is_some() || r.resource.is_some());
            // A justified run's box counts the word space left after its last glyph, which its
            // text does not have, so measure the ink only.
            let trailing = match source.origin.raw_spacing {
                Some((tc, _)) if source.gap_after => tc * source.origin.state.scale * across(source),
                _ => 0.0,
            };
            let factor = if nominal > 0.0 && !changed_face { ((source.rect[2] - source.rect[0] - trailing) / nominal).clamp(0.5, 2.0) } else { 1.0 };
            calibration.insert(index, factor);
        }
    }
    // Its rewrapped rows are justified again, with their own spacing: a row keeps neither the word
    // space nor the stretch of the source row it happens to sit on, which fit other words.
    let column_right = if style.width.is_none() && style.align.is_none() { justified_edge(block, lines) } else { None };
    let justified = column_right.is_some();
    if justified {
        calibration.values_mut().for_each(|factor| *factor = 1.0);
    }
    let word_spacing_of = |source: &TextLine| if justified { 0.0 } else { source.origin.state.word_spacing };
    // The advance of a run of characters that share their source line and font. Each word is
    // measured whole, so that letters drawn as one glyph (a ligature the subset keeps in place of
    // its letters) count as drawn; a word the font can't show is the sum of the letters it can.
    let segment_advance = |segment: &[(char, usize, String)]| -> f64 {
        let Some(item) = segment.first() else { return 0.0 };
        let source = lines.get(item.1).unwrap_or(first);
        let Some(m) = metrics.get(&item.2) else { return 0.0 };
        let size = size_of(source, item.1);
        let space = source.origin.state.space_advance(source_space(doc, &fonts, m));
        let char_spacing = overrides
            .get(&item.1)
            .and_then(|r| r.char_spacing)
            .or(style.char_spacing)
            .map_or(source.origin.state.char_spacing, |c| c / source.origin.k.max(1e-6));
        let word_spacing = word_spacing_of(source);
        let one = |text: &str| source_width(m, text, size, space, char_spacing, word_spacing);
        let string: String = segment.iter().map(|v| v.0).collect();
        let text_width: f64 = string
            .split_inclusive(' ')
            .flat_map(|chunk| match chunk.strip_suffix(' ') {
                Some(word) => [word, " "],
                None => [chunk, ""],
            })
            .filter(|chunk| !chunk.is_empty())
            .map(|chunk| {
                source_width_with(m, chunk, size, space, char_spacing, word_spacing, true)
                    .unwrap_or_else(|| chunk.chars().map(|c| one(&c.to_string())).sum())
            })
            .sum();
        text_width
            * overrides.get(&item.1).and_then(|r| r.scale).or(style.scale).map_or(source.origin.state.scale, |s| (s / 100.0).clamp(0.1, 10.0))
            * across(source)
            * calibration.get(&item.1).copied().unwrap_or(1.0)
    };
    let measure = |items: &[(char, usize, String)]| -> Result<f64, EditError> {
        let mut width = 0.0;
        let mut at = 0;
        while let Some(item) = items.get(at) {
            let mut end = at + 1;
            while items.get(end).is_some_and(|v| v.1 == item.1 && v.2 == item.2) {
                end += 1;
            }
            let segment = items.get(at..end).unwrap_or_default();
            let string: String = segment.iter().map(|v| v.0).collect();
            if let Some((_, shaped, _)) = shape_source(doc, &fonts, &item.2, &string)? {
                let source = lines.get(item.1).unwrap_or(first);
                let scale =
                    overrides.get(&item.1).and_then(|r| r.scale).or(style.scale).map_or(source.origin.state.scale, |s| (s / 100.0).clamp(0.1, 10.0));
                let spacing = overrides
                    .get(&item.1)
                    .and_then(|r| r.char_spacing)
                    .or(style.char_spacing)
                    .map_or(source.origin.state.char_spacing, |s| s / source.origin.k.max(1e-6));
                width += (shaped.advance * size_of(source, item.1)
                    + spacing * string.chars().count() as f64
                    + word_spacing_of(source) * string.matches(' ').count() as f64)
                    * scale
                    * source.origin.k;
            } else {
                width += segment_advance(segment);
            }
            at = end;
        }
        Ok(width)
    };
    // The source rows in groups, one per paragraph a hard break ends (a wrapped row stays with the
    // row it continues). A rewritten row sits on the row at the same place in the same group of the
    // source, so a paragraph that gains or loses a row does not move the next one's position,
    // indent or gap onto the wrong row.
    let source_groups: Vec<std::ops::Range<usize>> = {
        let soft = soft_breaks(block, lines);
        let mut groups = Vec::new();
        let mut start = 0;
        for (k, is_soft) in soft.iter().enumerate() {
            if !is_soft {
                groups.push(start..k + 1);
                start = k + 1;
            }
        }
        if start < block.rows.len() {
            groups.push(start..block.rows.len());
        }
        groups
    };
    // The source row for a row `k` rows into group `group` of the rewrite; the last row of the
    // group when the rewrite has more rows there, the last row of the block past its last group.
    let source_row = |(group, k): (usize, usize)| -> Option<usize> {
        match source_groups.get(group) {
            Some(range) => Some((range.start.saturating_add(k)).min(range.end.saturating_sub(1))),
            None => block.rows.len().checked_sub(1),
        }
    };
    // A row is drawn from its source row's left edge (a paragraph's indented first row starts
    // further right), so it has that much less of the width to fill; rows added past the source's
    // follow the last one. With an explicit width or alignment every row starts at the block's edge.
    let indent_of = |slot: (usize, usize)| {
        if style.width.is_some() || style.align.is_some() {
            return 0.0;
        }
        let indent = |r: &Vec<usize>| row_rect(r, lines).map_or(0.0, |rect| (rect[0] - block.rect[0]).max(0.0));
        source_row(slot).and_then(|row| block.rows.get(row)).map_or(0.0, indent)
    };
    let mut rows: Vec<Vec<(char, usize, String)>> = Vec::new();
    // Whether a row ended because the next word did not fit, not at an explicit break or the end.
    let mut wrapped: Vec<bool> = Vec::new();
    // Where each row sits among the source's groups: (group, row within it).
    let mut slots: Vec<(usize, usize)> = Vec::new();
    let mut slot = (0usize, 0usize);
    let next_slot = |wrapped: bool, slot: &mut (usize, usize)| {
        *slot = if wrapped { (slot.0, slot.1.saturating_add(1)) } else { (slot.0.saturating_add(1), 0) };
    };
    let mut row = Vec::new();
    let mut row_width = 0.0;
    // Wrap at word boundaries, retaining explicit source row breaks and whitespace.
    let mut at = 0;
    while at < chars.len() {
        let Some(item) = chars.get(at) else { break };
        if item.0 == '\n' {
            rows.push(std::mem::take(&mut row));
            wrapped.push(false);
            slots.push(slot);
            next_slot(false, &mut slot);
            row_width = 0.0;
            at += 1;
            continue;
        }
        let mut end = at + 1;
        if !item.0.is_whitespace() {
            while chars.get(end).is_some_and(|c| !c.0.is_whitespace()) {
                end += 1;
            }
        }
        let word = chars.get(at..end).unwrap_or_default();
        let w = measure(word)?;
        if !row.is_empty() && !item.0.is_whitespace() && row_width + w > width - indent_of(slot).min(width * 0.5) + 0.5 {
            while row.last().is_some_and(|c: &(char, usize, String)| c.0.is_whitespace()) {
                row.pop();
            }
            rows.push(std::mem::take(&mut row));
            wrapped.push(true);
            slots.push(slot);
            next_slot(true, &mut slot);
            row_width = 0.0;
        }
        row.extend_from_slice(word);
        row_width += w;
        at = end;
    }
    if !row.is_empty() {
        rows.push(row);
        wrapped.push(false);
        slots.push(slot);
    }
    for row in &rows {
        let text: String = row.iter().map(|v| v.0).collect();
        if cleonpdf_fonts::source_shaping::required(&text) && row.first().is_some_and(|first| row.iter().any(|v| v.1 != first.1 || v.2 != first.2)) {
            return Err(EditError::Invalid(
                "contextual/bidi text across font or style boundaries needs a uniform full-face row; mixed contextual runs are not yet supported"
                    .into(),
            ));
        }
    }
    let measured: Vec<_> = rows.iter().map(|r| measure(r)).collect::<Result<_, _>>()?;
    let mut shaped_runs = HashMap::new();
    let mut segment_advances = HashMap::new();
    for (row_index, row) in rows.iter().enumerate() {
        let mut at = 0;
        while let Some(item) = row.get(at) {
            let mut end = at + 1;
            while row.get(end).is_some_and(|v| v.1 == item.1 && v.2 == item.2) {
                end += 1;
            }
            segment_advances.insert((row_index, at), segment_advance(row.get(at..end).unwrap_or_default()));
            let string: String = row.get(at..end).unwrap_or_default().iter().map(|v| v.0).collect();
            if let Some((bytes, shaped, family)) = shape_source(doc, &fonts, &item.2, &string)? {
                shaped_runs.insert((row_index, at), (bytes, shaped, family));
            }
            at = end;
        }
    }
    let mut glyph_resources = HashMap::new();
    for (key, (bytes, shaped, family)) in &shaped_runs {
        let mappings: Vec<_> = shaped.glyphs.iter().map(|g| (g.text.clone(), g.id)).collect();
        let resource = cleonpdf_fonts::embedding::embed_mapping(doc, &mut fonts, bytes, family, &mappings).map_err(EditError::Invalid)?;
        glyph_resources.insert(*key, resource);
    }
    let n = cleonpdf_content::num;
    let mut block_ops = vec![Op::new("q", vec![])];
    block_ops.extend(reveal_ops(block, lines, style, first.origin.ctm)?);
    let back = Matrix([first.origin.ctm[0], first.origin.ctm[1], first.origin.ctm[2], first.origin.ctm[3], 0.0, 0.0])
        .invert()
        .ok_or_else(|| EditError::Invalid("the paragraph is drawn in a space it cannot be edited in".into()))?;
    let (tx, ty) = back.apply(dx, dy);
    block_ops.push(Op::new("cm", vec![n(1.0), n(0.0), n(0.0), n(1.0), n(tx), n(ty)]));
    let centre = (block.rect[0] + block.rect[2]) / 2.0;
    let lefts: Vec<_> = block.rows.iter().filter_map(|r| row_rect(r, lines).map(|r| r[0])).collect();
    let left_span = lefts.iter().copied().fold(f64::NEG_INFINITY, f64::max) - lefts.iter().copied().fold(f64::INFINITY, f64::min);
    let centered = block.rows.len() > 1
        && left_span > first.size * 0.5
        && block.rows.iter().all(|row| row_rect(row, lines).is_some_and(|r| ((r[0] + r[2]) / 2.0 - centre).abs() < first.size));
    let source_leading = block
        .rows
        .windows(2)
        .filter_map(|rows| {
            let a = rows[0].first().and_then(|i| lines.get(*i))?;
            let b = rows[1].first().and_then(|i| lines.get(*i))?;
            Some((a.origin.baseline - b.origin.baseline).abs())
        })
        .rfind(|v| *v > 0.0)
        .unwrap_or(first.size * 1.5);
    let baseline_of = |row: usize| block.rows.get(row).and_then(|r| r.first()).and_then(|i| lines.get(*i)).map(|l| l.origin.baseline);
    let mut baseline = first.origin.baseline;
    for (row_index, row) in rows.iter().enumerate() {
        let slot = slots.get(row_index).copied().unwrap_or((usize::MAX, 0));
        let exact = source_groups.get(slot.0).and_then(|range| (range.start.saturating_add(slot.1) < range.end).then_some(range.start + slot.1));
        let anchor = exact.and_then(|i| block.rows.get(i)).and_then(|r| r.first()).and_then(|i| lines.get(*i));
        if style.line_spacing.is_none() && style.size.is_none() && row_index > 0 {
            // Down from the row above by what separates the source rows this one and that one sit
            // on: the leading inside a paragraph, the gap between paragraphs at its first row.
            let previous = slots.get(row_index - 1).copied().unwrap_or((usize::MAX, 0));
            let step = match exact {
                Some(here) if slot.0 == previous.0 => {
                    let above = source_row(previous).filter(|above| *above < here);
                    above.and_then(baseline_of).zip(baseline_of(here)).map(|(above, here)| above - here)
                }
                // The first row of a group: from the last row of the group before it.
                Some(here) if slot.1 == 0 && here > 0 => baseline_of(here - 1).zip(baseline_of(here)).map(|(above, here)| above - here),
                _ => None,
            };
            let step = step.unwrap_or(source_leading);
            baseline -= if step.is_finite() { step } else { source_leading };
        }
        let anchor = anchor.unwrap_or(first);
        let w = measured.get(row_index).copied().unwrap_or(0.0);
        let align = style.align.unwrap_or(if centered { crate::added::Align::Center } else { crate::added::Align::Left });
        // A row the rewrite adds beyond the source's rows follows the last source row (its hanging
        // indent and width), not the whole block, whose left edge is under a label such as "iii)".
        let original_rect = source_row(slot).and_then(|row| block.rows.get(row)).and_then(|row| row_rect(row, lines)).unwrap_or(block.rect);
        let left = if style.width.is_none() && style.align.is_none() { original_rect[0] } else { block.rect[0] };
        let available = if style.width.is_none() && style.align.is_none() { original_rect[2] - original_rect[0] } else { width };
        let mut x = left
            + match align {
                crate::added::Align::Center => (available - w) / 2.0,
                crate::added::Align::Right => available - w,
                _ => 0.0,
            };
        // A row that wrapped in a justified paragraph is filled to the column's right edge by
        // widening its spaces equally, up to one em: a row only one long word short stays ragged.
        let gaps = row.iter().filter(|c| c.0 == ' ').count();
        let gap = match column_right {
            Some(right) if wrapped.get(row_index) == Some(&true) && gaps > 0 && !shaped_runs.keys().any(|key| key.0 == row_index) => {
                let each = (right - left - w) / gaps as f64;
                if each > 0.0 && each <= anchor.size.max(1.0) { each } else { 0.0 }
            }
            _ => 0.0,
        };
        let mut pos = 0;
        while pos < row.len() {
            let Some(item) = row.get(pos) else { break };
            let source = lines.get(item.1).unwrap_or(first);
            let mut end = pos + 1;
            while row.get(end).is_some_and(|other| other.1 == item.1 && other.2 == item.2) {
                end += 1;
            }
            let segment = row.get(pos..end).unwrap_or_default();
            let string: String = segment.iter().map(|c| c.0).collect();
            let m = metrics.get(&item.2).ok_or_else(|| EditError::Invalid("the paragraph font is missing".into()))?;
            let mut state = source.origin.state.clone();
            state.word_spacing = word_spacing_of(source);
            state.font = Some((item.2.clone(), size_of(source, item.1)));
            if let Some(c) = overrides.get(&item.1).and_then(|r| r.char_spacing).or(style.char_spacing) {
                state.char_spacing = c / source.origin.k.max(1e-6);
            }
            if let Some(s) = overrides.get(&item.1).and_then(|r| r.scale).or(style.scale) {
                state.scale = (s / 100.0).clamp(0.1, 10.0);
            }
            if !shaped_runs.contains_key(&(row_index, pos)) {
                state.scale *= calibration.get(&item.1).copied().unwrap_or(1.0);
            }
            if let Some([r, g, b]) = overrides.get(&item.1).and_then(|r| r.color).or(style.color) {
                state.fill = vec![Op::new("rg", vec![n(r), n(g), n(b)])];
            }
            let inverse = Matrix(first.origin.ctm).invert().ok_or_else(|| EditError::Invalid("the paragraph has a singular transform".into()))?;
            let mut tm = Matrix(source.origin.tm).then(&Matrix(source.origin.ctm)).then(&inverse).0;
            let (ax, ay) = back.apply(x - source.origin.x, baseline - source.origin.baseline);
            tm[4] += ax;
            tm[5] += ay;
            let mut segment_width = segment_advances.get(&(row_index, pos)).copied().unwrap_or(0.0);
            if let Some((_, shaped, _)) = shaped_runs.get(&(row_index, pos)) {
                let resource = glyph_resources.get(&(row_index, pos)).ok_or_else(|| EditError::Invalid("shaped font is missing".into()))?;
                let mut properties = Dict::new();
                properties.set(b"ActualText".to_vec(), Object::String(PdfString::text(&string)));
                block_ops.push(Op::new("BDC", vec![Object::name("Span"), Object::Dict(properties)]));
                state.font = Some((resource.clone(), size_of(source, item.1)));
                // Absolute glyph matrices preserve marks and contextual positions; font-program
                // codes are separate from Unicode and ToUnicode/ActualText keep logical text.
                let size = size_of(source, item.1);
                let mut extra = 0.0;
                for (i, glyph) in shaped.glyphs.iter().enumerate() {
                    let mut matrix = tm;
                    let x = (glyph.position[0] * size + extra) * state.scale;
                    let y = glyph.position[1] * size;
                    matrix[4] += matrix[0] * x + matrix[2] * y;
                    matrix[5] += matrix[1] * x + matrix[3] * y;
                    let code = u16::try_from(i + 1).map_err(|_| EditError::Invalid("shaped glyph limit".into()))?;
                    block_ops.push(Op::new("BT", vec![]));
                    block_ops.extend(state.ops());
                    block_ops.push(Op::new("Tm", matrix.map(n).to_vec()));
                    block_ops.push(Op::new("Tj", vec![Object::String(PdfString::literal(code.to_be_bytes().to_vec()))]));
                    block_ops.push(Op::new("ET", vec![]));
                    extra += state.char_spacing * glyph.text.chars().count() as f64 + state.word_spacing * glyph.text.matches(' ').count() as f64;
                }
                block_ops.push(Op::new("EMC", vec![]));
                segment_width = (shaped.advance * size + extra) * state.scale * source.origin.k;
            } else {
                block_ops.push(Op::new("BT", vec![]));
                block_ops.extend(state.ops());
                block_ops.push(Op::new("Tm", tm.iter().map(|v| n(*v)).collect()));
                // The row's slack in text-space units, before the run's scale and transform.
                let gap_text = gap / (state.scale * source.origin.k).max(1e-6);
                block_ops.extend(source_show_spaced(
                    m,
                    &string,
                    size_of(source, item.1),
                    state.space_advance(source_space(doc, &fonts, m)),
                    state.char_spacing,
                    state.word_spacing,
                    gap_text,
                )?);
                block_ops.push(Op::new("ET", vec![]));
                segment_width += gap * segment.iter().filter(|c| c.0 == ' ').count() as f64;
            }
            if underlines.get(&item.1).copied().or(style.underline) == Some(true) {
                let [r, g, b] = overrides.get(&item.1).and_then(|r| r.color).or(style.color).unwrap_or(source.color);
                let underline_size = size_of(source, item.1) * source.origin.k;
                let (x0, y0) = back.apply(x - first.origin.ctm[4], baseline - first.origin.ctm[5] - underline_size * 0.12);
                let (x1, y1) = back.apply(x + segment_width - first.origin.ctm[4], baseline - first.origin.ctm[5] - underline_size * 0.12);
                block_ops.push(Op::new("RG", vec![n(r), n(g), n(b)]));
                block_ops.push(Op::new("w", vec![n(underline_size * 0.06 / first.origin.ctm[2].hypot(first.origin.ctm[3]).max(1e-6))]));
                block_ops.push(Op::new("m", vec![n(x0), n(y0)]));
                block_ops.push(Op::new("l", vec![n(x1), n(y1)]));
                block_ops.push(Op::new("S", vec![]));
            }
            x += segment_width;
            pos = end;
        }
        if style.line_spacing.is_some() || style.size.is_some() {
            baseline -= style.line_spacing.unwrap_or(1.5).clamp(0.5, 5.0) * style.size.unwrap_or(anchor.size);
        }
    }
    block_ops.push(Op::new("Q", vec![]));
    let streams = content_streams(doc, &p.dict);
    let pieces = Pieces::join(&streams.iter().map(|(_, d)| d.as_slice()).collect::<Vec<_>>());
    let ops = pieces.parse().ops;
    let members: Vec<_> = block.lines.iter().filter_map(|i| lines.get(*i)).collect();
    let mut drop = coincident_ops(lines, &members);
    drop.extend(members.iter().flat_map(|l| l.ops.iter().copied()));
    let o = &first.origin;
    let start = first.ops.first().copied().unwrap_or(o.bt_op);
    let split = ops
        .get(o.bt_op..start)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .any(|(i, op)| matches!(op.op.as_slice(), b"Tj" | b"TJ" | b"'" | b"\"") && !drop.contains(&(o.bt_op + i)));
    let after = if split { &o.state } else { &o.bt_state };
    block_ops.extend(after.ops());
    if split {
        block_ops.insert(0, Op::new("ET", vec![]));
        block_ops.push(Op::new("BT", vec![]));
        block_ops.push(Op::new("Tm", o.tlm.iter().map(|v| n(*v)).collect()));
    }
    let at = if split { start } else { o.bt_op };
    let data = splice(&pieces, &ops, |i| (if i == at { std::mem::take(&mut block_ops) } else { Vec::new() }, !drop.contains(&i)));
    let contents = rewritten_contents(doc, &streams, data);
    res.set(b"Font".to_vec(), Object::Dict(fonts));
    doc.update_dict(p.obj, |d| {
        d.set(b"Contents".to_vec(), contents);
        d.set(b"Resources".to_vec(), Object::Dict(res));
    })?;
    Ok(LineEdit { substituted })
}
