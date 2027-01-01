//! Compare files: the text differences between two open documents, a report, and the
//! differences marked as comments in the newer one.

use std::sync::Arc;

pub use cleonpdf_compare::{Change, Comparison, Kind, Side};

use crate::{DocId, Edit, EditError, Markup, NewAnnotation, NoteIcon, Session, Shape};

/// Acrobat's compare colours: replaced blue, inserted green, deleted red.
pub fn colour(kind: Kind) -> crate::Rgb {
    match kind {
        Kind::Replaced => [0.2, 0.45, 0.95],
        Kind::Inserted => [0.2, 0.75, 0.3],
        Kind::Deleted => [0.9, 0.25, 0.25],
    }
}

impl crate::Document {
    /// Standards ▸ Verify PDF/A: the rules the document breaks for `level`.
    pub fn pdfa_verify(&self, level: cleonpdf_preflight::Level) -> Vec<cleonpdf_preflight::Issue> {
        self.editor.as_ref().map(|e| cleonpdf_preflight::verify(&e.cos, level)).unwrap_or_default()
    }

    /// The standards the document declares (Standards panel).
    pub fn standards(&self) -> cleonpdf_preflight::Declared {
        self.editor.as_ref().map(|e| cleonpdf_preflight::declared(&e.cos)).unwrap_or_default()
    }

    /// Every word of the document in reading order, with page and box.
    pub fn words(&self) -> Vec<cleonpdf_compare::Word> {
        let config = cleonpdf_render::RenderConfig { password: self.password.as_deref().map(Arc::from), ..Default::default() };
        let mut r = cleonpdf_render::PageRenderer::new(self.bytes.clone(), config);
        let mut out = Vec::new();
        for (page, info) in self.info.pages.iter().enumerate() {
            let res = r.render(cleonpdf_render::RenderRequest { page, kind: cleonpdf_render::RequestKind::Text, scale: 1.0, ..Default::default() });
            if let Some(t) = res.text {
                out.extend(crate::js::page_words(&t, info).into_iter().map(|(text, rect)| cleonpdf_compare::Word { text, page, rect }));
            }
        }
        out
    }
}

impl Session {
    /// Compare files: the text differences from document `old` to document `new`.
    pub fn compare(&self, old: DocId, new: DocId) -> Result<Comparison, EditError> {
        let a = self.get(old).ok_or(EditError::NoDocument)?;
        let b = self.get(new).ok_or(EditError::NoDocument)?;
        Ok(cleonpdf_compare::compare(&a.words(), &b.words()))
    }

    /// Visual compare: regions where page n of `new` looks different from page n of `old`
    /// (rendered at `dpi`), as (page, user-space box in `new`).
    pub fn compare_visual(&self, old: DocId, new: DocId, dpi: f32) -> Result<Vec<(usize, [f64; 4])>, EditError> {
        let a = self.get(old).ok_or(EditError::NoDocument)?;
        let b = self.get(new).ok_or(EditError::NoDocument)?;
        let renderer = |d: &crate::Document| {
            cleonpdf_render::PageRenderer::new(
                d.bytes.clone(),
                cleonpdf_render::RenderConfig { password: d.password.as_deref().map(Arc::from), ..Default::default() },
            )
        };
        let (mut ra, mut rb) = (renderer(a), renderer(b));
        let scale = dpi.clamp(18.0, 150.0) / 72.0;
        let mut out = Vec::new();
        for (page, info) in b.info.pages.iter().enumerate().take(a.info.pages.len()) {
            let req = cleonpdf_render::RenderRequest { page, scale, ..Default::default() };
            let (x, y) = (ra.render(req), rb.render(req));
            if x.error.is_some() || y.error.is_some() {
                continue;
            }
            let s = y.width as f32 / info.width.max(1e-3);
            for r in cleonpdf_compare::visual_regions((&y.rgba, y.width, y.height), (&x.rgba, x.width, x.height), 24) {
                let p = info.view_to_user(r[0] as f32 / s, r[1] as f32 / s);
                let q = info.view_to_user(r[2] as f32 / s, r[3] as f32 / s);
                out.push((page, [p[0].min(q[0]) as f64, p[1].min(q[1]) as f64, p[0].max(q[0]) as f64, p[1].max(q[1]) as f64]));
            }
        }
        Ok(out)
    }

    /// The compare report as a new PDF (not opened).
    pub fn compare_report(&self, old: DocId, new: DocId) -> Result<Arc<Vec<u8>>, EditError> {
        let c = self.compare(old, new)?;
        let name = |id| self.get(id).map(|d| d.name.clone()).unwrap_or_default();
        self.create_report("Compare Report", &cleonpdf_compare::report(&c, &name(old), &name(new)))
    }

    /// Mark the differences in `new` as comments: highlights over replaced and inserted text
    /// (blue, green) and a note where text was deleted (red), authored "Compare". One undoable
    /// step; returns how many comments were added.
    pub fn mark_differences(&mut self, old: DocId, new: DocId) -> Result<usize, EditError> {
        let c = self.compare(old, new)?;
        let mut edits = Vec::new();
        for ch in &c.changes {
            let color = colour(ch.kind);
            let contents = match ch.kind {
                Kind::Replaced => format!("Replaced: \"{}\" with \"{}\"", ch.old.text, ch.new.text),
                Kind::Inserted => format!("Inserted: \"{}\"", ch.new.text),
                Kind::Deleted => format!("Deleted: \"{}\"", ch.old.text),
            };
            let shape = if ch.new.rects.is_empty() {
                let Some(r) = ch.new.near else { continue };
                Shape::Note { at: [r[0], r[3]], icon: NoteIcon::Note }
            } else {
                Shape::TextMarkup {
                    kind: Markup::Highlight,
                    quads: ch.new.rects.iter().map(|r| [r[0], r[3], r[2], r[3], r[0], r[1], r[2], r[1]]).collect(),
                }
            };
            let mut style = crate::Style::default_for(&shape);
            style.color = color;
            edits.push(Edit::AddAnnotation(NewAnnotation { page: ch.new.page, shape, style, contents, author: "Compare".into() }));
        }
        let n = edits.len();
        if n > 0 {
            self.apply(new, Edit::Batch { label: "Mark differences".into(), edits })?;
        }
        Ok(n)
    }
}

/// Export a PDF ▸ Word, PowerPoint, HTML or RTF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfficeFormat {
    Docx,
    Pptx,
    Html,
    Rtf,
}

impl OfficeFormat {
    pub fn extension(self) -> &'static str {
        match self {
            OfficeFormat::Docx => "docx",
            OfficeFormat::Pptx => "pptx",
            OfficeFormat::Html => "html",
            OfficeFormat::Rtf => "rtf",
        }
    }

    pub fn from_extension(ext: &str) -> Option<OfficeFormat> {
        match ext.to_ascii_lowercase().as_str() {
            "docx" => Some(OfficeFormat::Docx),
            "pptx" => Some(OfficeFormat::Pptx),
            "html" | "htm" => Some(OfficeFormat::Html),
            "rtf" => Some(OfficeFormat::Rtf),
            _ => None,
        }
    }
}

/// A reading block as export paragraphs (text, box in user space, line count). Reading blocks
/// can join paragraphs that are only set apart by extra space; a block is split where the gap
/// between two of its lines is clearly wider than its narrowest one, so each paragraph keeps its
/// own line spacing and the space before it. Rotated and vertical blocks, and blocks whose rows
/// can't be matched to their text, stay whole (and are not marked justified).
fn paragraphs(b: &cleonpdf_edit::TextBlock, lines: &[cleonpdf_edit::TextLine]) -> Vec<(String, [f64; 4], usize, f64, bool)> {
    let whole = || vec![(b.text.clone(), b.rect, b.rows.len().max(1), 0.0, false)];
    let texts: Vec<&str> = b.editor_text.split('\n').collect();
    if b.rotation.abs() > 0.1 || b.vertical || b.rows.len() < 2 || texts.len() != b.rows.len() {
        return whole();
    }
    let mut rows: Vec<[f64; 4]> = Vec::with_capacity(b.rows.len());
    for row in &b.rows {
        let mut rect: Option<[f64; 4]> = None;
        for r in row.iter().filter_map(|&li| lines.get(li)).map(|l| l.rect) {
            let u = rect.get_or_insert(r);
            *u = [u[0].min(r[0]), u[1].min(r[1]), u[2].max(r[2]), u[3].max(r[3])];
        }
        match rect {
            Some(r) if r.iter().all(|v| v.is_finite()) => rows.push(r),
            _ => return whole(),
        }
    }
    let gaps: Vec<f64> = rows.windows(2).map(|w| w[0][3] - w[1][3]).collect();
    let narrowest = gaps.iter().copied().fold(f64::INFINITY, f64::min);
    if !(narrowest.is_finite() && narrowest > 0.0) {
        return whole();
    }
    // A paragraph is justified when its rows but the last end at one right edge (the editor's
    // rule) and its rows after the first start at one left edge (within a point): a right-aligned block also ends
    // flush, but its rows start at different places, and Word would stretch them across.
    let justified = |part: &[[f64; 4]]| {
        let left = part.iter().map(|r| r[0]).fold(f64::INFINITY, f64::min);
        let rights: Vec<f64> = part.iter().rev().skip(1).map(|r| r[2]).collect();
        let lefts = part.iter().skip(1).map(|r| r[0]);
        let (lo, hi) = lefts.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), l| (lo.min(l), hi.max(l)));
        cleonpdf_edit::justified_right_edge(&rights, left).is_some() && hi - lo <= 1.0
    };
    let mut out = Vec::new();
    let mut start = 0;
    for end in 1..=rows.len() {
        let breaks = end == rows.len() || gaps.get(end - 1).is_some_and(|g| *g > narrowest * 1.35 + 1.0);
        if !breaks {
            continue;
        }
        let (part, text) = (rows.get(start..end).unwrap_or_default(), texts.get(start..end).unwrap_or_default());
        let rect = part
            .iter()
            .skip(1)
            .fold(part.first().copied().unwrap_or(b.rect), |u, r| [u[0].min(r[0]), u[1].min(r[1]), u[2].max(r[2]), u[3].max(r[3])]);
        let mut joined = String::new();
        for t in text.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
            if !joined.is_empty() && !joined.ends_with('-') {
                joined.push(' ');
            }
            joined.push_str(t);
        }
        // The distance between the part's line tops, which Word keeps as its line pitch.
        let pitch = match (part.first(), part.last()) {
            (Some(f), Some(l)) if part.len() > 1 => (f[3] - l[3]) / (part.len() - 1) as f64,
            _ => 0.0,
        };
        out.push((joined, rect, end - start, pitch, justified(part)));
        start = end;
    }
    if out.len() < 2 {
        let pitch = match (rows.first(), rows.last()) {
            (Some(f), Some(l)) => (f[3] - l[3]) / (rows.len() - 1) as f64,
            _ => 0.0,
        };
        vec![(b.text.clone(), b.rect, rows.len(), pitch, justified(&rows))]
    } else {
        out
    }
}

impl crate::Document {
    /// The pages as paragraphs and images (for Word, HTML and RTF export), including what
    /// form XObjects draw.
    pub fn export_pages(&self) -> Vec<cleonpdf_export::Page> {
        let Some(cos) = self.editor.as_ref().map(|e| &e.cos) else { return Vec::new() };
        self.info
            .pages
            .iter()
            .enumerate()
            .map(|(i, info)| {
                // Export uses the visible page in points, y up. Raw PDF coordinates include
                // CropBox offsets and precede /Rotate and /UserUnit.
                let visible_rect = |r: [f64; 4]| {
                    let a = info.user_to_view(r[0] as f32, r[1] as f32);
                    let b = info.user_to_view(r[2] as f32, r[3] as f32);
                    [a[0].min(b[0]) as f64, (info.height - a[1].max(b[1])) as f64, a[0].max(b[0]) as f64, (info.height - a[1].min(b[1])) as f64]
                };
                let crop_width = f64::from(info.crop[2] - info.crop[0]);
                let display_width = f64::from(if info.rotation % 180 == 0 { info.width } else { info.height });
                let unit = if crop_width > 0.0 && crop_width.is_finite() && display_width.is_finite() { display_width / crop_width } else { 1.0 };
                let (reading, lines) = cleonpdf_edit::reading_blocks_with_lines(cos, i).unwrap_or_default();
                let blocks = reading
                    .into_iter()
                    .filter(|b| !b.text.trim().is_empty())
                    .flat_map(|b| {
                        let f = b.base_font.to_ascii_lowercase();
                        let (bold, italic) =
                            (f.contains("bold") || f.contains("black") || f.contains("heavy"), f.contains("italic") || f.contains("oblique"));
                        let font = cleonpdf_export::family(&b.base_font);
                        paragraphs(&b, &lines)
                            .into_iter()
                            .map(|(text, rect, rows, pitch, justified)| cleonpdf_export::Block {
                                text,
                                rect: visible_rect(rect),
                                size: b.size * unit,
                                bold,
                                italic,
                                color: b.color,
                                rotation: b.rotation - f64::from(info.rotation),
                                font: font.clone(),
                                rows,
                                pitch: pitch * unit,
                                justified,
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect();
                let images = cleonpdf_edit::reading_images(cos, i)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|im| {
                        let (ext, bytes) = cleonpdf_create::image_file(cos, im.object?).ok()?;
                        Some(cleonpdf_export::Image {
                            ext: if ext == "jpg" { "jpg" } else { "png" },
                            bytes,
                            rect: visible_rect(im.rect),
                            size: [im.matrix[0].hypot(im.matrix[1]) * unit, im.matrix[2].hypot(im.matrix[3]) * unit],
                            rotation: im.matrix[1].atan2(im.matrix[0]).to_degrees() - f64::from(info.rotation),
                        })
                    })
                    .collect();
                cleonpdf_export::Page { width: info.width as f64, height: info.height as f64, blocks, images }
            })
            .collect()
    }

    /// The document as a Word, PowerPoint, HTML or RTF file.
    pub fn export_office(&self, format: OfficeFormat) -> Vec<u8> {
        let pages = self.export_pages();
        let title = self.info.title.clone().unwrap_or_else(|| self.name.trim_end_matches(".pdf").to_string());
        match format {
            OfficeFormat::Docx => cleonpdf_export::docx(&pages, &title),
            OfficeFormat::Pptx => cleonpdf_export::pptx(&pages, &title),
            OfficeFormat::Html => cleonpdf_export::html(&pages, &title).into_bytes(),
            OfficeFormat::Rtf => cleonpdf_export::rtf(&pages).into_bytes(),
        }
    }
}
