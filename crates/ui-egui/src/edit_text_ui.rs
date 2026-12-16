//! Edit a PDF ▸ Edit text & images: boxes around the paragraphs and images already on the page.
//! Click a paragraph to edit it in place (⌘Enter or clicking away applies and rewraps it to the
//! box, Esc cancels); drag it to move it, or drag the handle at either end of its baseline (its
//! left or right edge when upright, along the way it reads when turned) to rewrap it to a new
//! width. Click an image to select it: drag to move, drag a corner to resize (keeping
//! its proportions), right-click for rotate, flip, replace, save and delete; Delete removes it.

use std::collections::BTreeMap;
use std::sync::Arc;

use cleonpdf_engine::{Edit, ObjectKind, ObjectTarget};
use cleonpdf_render::DocInfo;
use egui::{Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Stroke, Vec2};

use crate::canvas::{DocView, PageXform};

const ACCENT: Color32 = Color32::from_rgb(0x14, 0x73, 0xE6);
/// The frame of a draft that would be drawn over other text, and the tint of that text.
const COVERS: Color32 = Color32::from_rgb(0xE0, 0x8A, 0x00);

/// A cached, read-only page background. The source glyphs are removed before rasterization;
/// colour, pictures and unselected text beneath the editor remain visible.
#[derive(Default)]
pub(crate) struct TextBackground {
    key: Option<(u64, usize, usize)>,
    renderer: Option<cleonpdf_render::RenderPool>,
    texture: Option<egui::TextureHandle>,
    tag: Option<u64>,
    received: Option<u64>,
    draft_key: Option<(String, cleonpdf_engine::BlockStyle)>,
    draft_rect: Option<[f64; 4]>,
    /// The boxes (user space) of the other paragraphs the draft would be drawn over.
    draft_covers: Vec<[f64; 4]>,
}

impl TextBackground {
    pub fn pending(&self) -> bool {
        self.renderer.is_some() && self.received != self.tag
    }

    pub fn prepare(&mut self, ctx: &egui::Context, doc: &cleonpdf_engine::Document, editor: Option<&LineEditor>, scale: f32) {
        let key = editor.map(|ed| (doc.edit_generation(), ed.page, ed.block));
        if self.key != key {
            *self = Self { key, ..Default::default() };
            if let Some((_, page, block)) = key {
                self.renderer = doc.text_edit_preview(page, block).ok().map(|p| p.renderer());
            }
        }
        if let Some(ed) = editor {
            let draft_key = (ed.text.clone(), ed.style());
            if self.draft_key.as_ref() != Some(&draft_key) {
                let layout = doc.text_edit_layout(ed.page, ed.block, &ed.text, &draft_key.1).ok();
                self.draft_rect = layout.as_ref().and_then(|layout| layout.draft_rect);
                let blocks = doc.text_blocks(ed.page);
                self.draft_covers =
                    layout.map_or_else(Vec::new, |layout| layout.covers.iter().filter_map(|i| blocks.get(*i)).map(|b| b.rect).collect());
                self.draft_key = Some(draft_key);
            }
        }
        let (Some((_, page, _)), Some(renderer)) = (self.key, self.renderer.as_ref()) else { return };
        let Some(p) = doc.info.pages.get(page) else { return };
        let max_side = ctx.input(|i| i.max_texture_side) as f32;
        let scale = scale.min(crate::canvas::BASE_SIDE.min(max_side) / p.width.max(p.height).max(1.0));
        let tag = (scale * 1000.0) as u64;
        if self.tag != Some(tag) {
            renderer.set_queue(vec![cleonpdf_render::RenderRequest { page, scale, tag, ..Default::default() }]);
            self.tag = Some(tag);
        }
        if let Some(out) = renderer.try_recv() {
            if out.error.is_some() {
                self.renderer = None;
                self.texture = None;
                return;
            }
            if out.request.tag == tag {
                self.texture = Some(ctx.load_texture(
                    "text-editor-background",
                    crate::canvas::texture_image([out.width as usize, out.height as usize], out.rgba),
                    egui::TextureOptions::LINEAR,
                ));
                self.received = Some(tag);
            }
        }
        if self.received != Some(tag) {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    pub fn ready(&self, page: usize, block: usize) -> bool {
        self.key.is_some_and(|(_, p, b)| (p, b) == (page, block)) && self.texture.is_some()
    }

    pub fn paint(&self, painter: &egui::Painter, xf: &PageXform, page: usize, editor: Option<&LineEditor>) {
        let Some(_) = editor.filter(|ed| ed.page == page && self.ready(page, ed.block)) else { return };
        let Some(tex) = &self.texture else { return };
        // Font metrics can underestimate the actual glyph ink. Paint the complete textless
        // page so overhanging glyphs cannot remain outside the estimated source rectangle.
        let painter = painter.with_clip_rect(painter.clip_rect().intersect(xf.rect));
        xf.paint_image(&painter, tex.id(), 0.0, 0.0, 1.0, 1.0);
    }
}

/// How many faint Edit-text outlines are drawn per page per frame. CAD plots can draw
/// ~1000 tiny images on one page; stroking all of them every frame (plus a hover query
/// per box) stalls the UI. Past this, only the selected and hovered boxes are outlined:
/// hit-testing still covers every image, so nothing becomes unselectable.
const MAX_OUTLINES: usize = 250;

/// A paragraph being edited.
#[derive(Clone, Debug, PartialEq)]
pub struct LineEditor {
    pub selection: Option<std::ops::Range<usize>>,
    pub font_resource: Option<String>,
    pub page: usize,
    pub block: usize,
    pub text: String,
    original: String,
    rect: Rect,
    /// The original PDF rectangle, in user space. It is converted again each frame so the editor
    /// stays attached while the page is zoomed, scrolled, or rotated.
    source_rect: [f32; 4],
    /// For vertical text, set each frame: the columns' spacing and the paragraph's width on
    /// screen.
    columns: Option<(f32, f32)>,
    multiline: bool,
    source: Option<(cleonpdf_engine::TextBlock, Vec<cleonpdf_engine::TextLine>)>,
    pub(crate) fonts: BTreeMap<String, String>,
    /// The draft extends outside the source container; its frame follows the live draft bounds.
    pub overflow: bool,
    /// The initial source container width in screen pixels.
    max_width: f32,
    /// Current screen-space size. Recomputed from the current page transform before painting.
    size: f32,
    focus: bool,
    /// The Format text panel's values, and what the paragraph had (to send only changes).
    pub look: cleonpdf_engine::AddedText,
    look0: cleonpdf_engine::AddedText,
    /// Underline, line spacing (× size; 0 = the paragraph's own), character spacing (pt) and
    /// horizontal scale (%), and what they were.
    pub extras: Extras,
    extras0: Extras,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extras {
    pub underline: bool,
    pub line_spacing: f64,
    pub char_spacing: f64,
    pub scale: f64,
}

impl Default for Extras {
    fn default() -> Self {
        Extras { underline: false, line_spacing: 0.0, char_spacing: 0.0, scale: 100.0 }
    }
}

/// Underline, line spacing, character spacing and horizontal scale for the paragraph being
/// edited (under Format text). Returns `true` when something changed.
pub(crate) fn extras_panel(ui: &mut egui::Ui, e: &mut Extras) -> bool {
    let before = *e;
    ui.horizontal(|ui| {
        if crate::icons::button(ui, "underline", 26.0, e.underline, tl!("Underline")).clicked() {
            e.underline = !e.underline;
        }
        let zero = tl!("Line spacing").to_string();
        let label = |v: f64| if v == 0.0 { zero.clone() } else { format!("{v:.2}×") };
        egui::ComboBox::from_id_salt("line-spacing").selected_text(label(e.line_spacing)).width(110.0).show_ui(ui, |ui| {
            for v in [1.0, 1.15, 1.5, 2.0] {
                ui.selectable_value(&mut e.line_spacing, v, label(v));
            }
        });
    });
    ui.horizontal(|ui| {
        let l = ui.label(tl!("Character spacing"));
        ui.add(egui::DragValue::new(&mut e.char_spacing).range(-5.0..=50.0).speed(0.1).suffix(" pt")).labelled_by(l.id);
    });
    ui.horizontal(|ui| {
        let l = ui.label(tl!("Horizontal scale"));
        ui.add(egui::DragValue::new(&mut e.scale).range(10.0..=400.0).speed(1.0).suffix(" %")).labelled_by(l.id);
    });
    *e != before
}

impl LineEditor {
    pub(crate) fn has_changes(&self) -> bool {
        self.text != self.original || self.look != self.look0 || self.extras != self.extras0
    }

    /// Extra width permitted by the editor. Source containers now remain fixed.
    pub fn growth(&self) -> Option<f32> {
        (self.max_width > self.rect.width()).then_some(self.max_width)
    }

    /// Whether the editor draws its text in vertical columns: upright characters top to bottom,
    /// the columns right to left (not text turned on its side).
    pub fn in_columns(&self) -> bool {
        self.columns.is_some()
    }

    /// Where the editor is on screen: for a paragraph that reads turned, the screen box around
    /// it, which it is edited in, turned.
    pub fn screen_rect(&self) -> Rect {
        self.rect
    }

    /// Whether the edited text differs from the original (unsaved changes).
    pub fn has_unsaved_text(&self) -> bool {
        self.text != self.original
    }

    /// The formatting the panel changed.
    pub fn style(&self) -> cleonpdf_engine::BlockStyle {
        let (l, o) = (&self.look, &self.look0);
        let mut style = cleonpdf_engine::BlockStyle {
            resource: self.font_resource.clone(),
            family: (l.family != o.family || l.bold != o.bold || l.italic != o.italic).then_some((l.family, l.bold, l.italic)),
            size: (l.size != o.size).then_some(l.size),
            color: (l.color != o.color).then_some(l.color),
            align: (l.align != o.align).then_some(l.align),
            underline: (self.extras.underline != self.extras0.underline).then_some(self.extras.underline),
            line_spacing: (self.extras.line_spacing != self.extras0.line_spacing && self.extras.line_spacing > 0.0)
                .then_some(self.extras.line_spacing),
            char_spacing: (self.extras.char_spacing != self.extras0.char_spacing).then_some(self.extras.char_spacing),
            scale: (self.extras.scale != self.extras0.scale).then_some(self.extras.scale),
            ..Default::default()
        };
        if let Some(range) = &self.selection
            && (style.family.is_some()
                || style.resource.is_some()
                || style.size.is_some()
                || style.color.is_some()
                || style.underline.is_some()
                || style.char_spacing.is_some()
                || style.scale.is_some())
        {
            style.ranges.push(cleonpdf_engine::RangeStyle {
                range: range.clone(),
                family: style.family.take(),
                resource: style.resource.take(),
                size: style.size.take(),
                color: style.color.take(),
                underline: style.underline.take(),
                char_spacing: style.char_spacing.take(),
                scale: style.scale.take(),
            });
        }
        style
    }

    /// After applying formatting: the paragraph now has it.
    pub fn applied(&mut self) {
        self.selection = None;
        self.font_resource = None;
        self.look0 = self.look.clone();
        self.extras0 = self.extras;
        self.original = self.text.clone();
        self.focus = true;
    }

    /// Adopt the rewritten paragraph's current geometry before the next overlay frame.
    pub(crate) fn refresh_source(&mut self, block: &cleonpdf_engine::TextBlock, lines: Vec<cleonpdf_engine::TextLine>) {
        self.source_rect = block.rect.map(|v| v as f32);
        self.multiline = block.rows.len() > 1;
        self.source = Some((block.clone(), lines));
        self.text = block.editor_text.clone();
        self.original = self.text.clone();
    }
}

/// The look shown for a paragraph: the family and weight guessed from its PDF font name.
fn source_look(base_font: &str, size: f64, color: [f64; 3], detected_bold: bool, detected_italic: bool) -> cleonpdf_engine::AddedText {
    use cleonpdf_engine::FontFamily as F;
    let name = base_font.to_ascii_lowercase();
    let family = if ["courier", "mono", "consolas", "menlo", "monaco", "lucida console"].iter().any(|s| name.contains(s)) {
        F::Courier
    } else if !name.contains("sans") && ["times", "serif", "roman", "cambria", "georgia", "palatino", "garamond"].iter().any(|s| name.contains(s)) {
        F::Times
    } else {
        F::Helvetica
    };
    cleonpdf_engine::AddedText {
        family,
        bold: detected_bold || ["bold", "black", "heavy", "semibold", "demi"].iter().any(|s| name.contains(s)),
        italic: detected_italic || ["italic", "oblique", "slanted"].iter().any(|s| name.contains(s)),
        size: (size * 10.0).round() / 10.0,
        color,
        ..Default::default()
    }
}

fn look_of(b: &cleonpdf_engine::TextBlock) -> cleonpdf_engine::AddedText {
    source_look(&b.base_font, b.size, b.color, b.bold, b.italic)
}

fn editor_font(look: &cleonpdf_engine::AddedText, size: f32) -> FontId {
    let family = match (look.family, look.bold) {
        (cleonpdf_engine::FontFamily::Courier, _) => FontFamily::Monospace,
        (_, true) => FontFamily::Name("semibold".into()),
        (_, false) => FontFamily::Proportional,
    };
    FontId::new(size, family)
}

fn color32(color: [f64; 3]) -> Color32 {
    Color32::from_rgb(
        (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// The dark box behind text too pale to read on white.
const DARK_EDITOR_FILL: Color32 = Color32::from_gray(0x26);

/// WCAG relative luminance of an sRGB colour.
fn luminance(c: Color32) -> f32 {
    let channel = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
}

/// WCAG contrast ratio between two colours (1 to 21).
fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The inline editor's background for text drawn in `text`: white, or a dark box when the text
/// reads better on that (white or pale text, which would vanish on white).
pub(crate) fn editor_fill(text: Color32) -> Color32 {
    if contrast(text, Color32::WHITE) >= contrast(text, DARK_EDITOR_FILL) { Color32::WHITE } else { DARK_EDITOR_FILL }
}

/// A selected page image, and what the pointer is doing to it.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageSelection {
    pub page: usize,
    pub index: usize,
    /// Dragging: the start point and, for a corner, the opposite corner (screen).
    drag: Option<(Pos2, Option<Pos2>)>,
}

impl ImageSelection {
    pub(crate) fn dragging(&self) -> bool {
        self.drag.is_some()
    }
}

/// Once a selected corner is grabbed, text under it cannot take over the gesture. The same
/// applies after the pointer leaves the image/page while dragging.
pub(crate) fn image_owns_pointer(ui: &egui::Ui, xf: &PageXform, page: usize, info: &DocInfo, view: &DocView) -> bool {
    let Some(selection) = view.image_selection.as_ref().filter(|s| s.page == page) else { return false };
    if selection.drag.is_some() {
        return true;
    }
    let Some(image) = view.edit_images.get(&page).and_then(|(_, images)| images.get(selection.index)) else { return false };
    let Some(rect) = image.visible_rect else { return false };
    let b = xf.user_rect(info, page, rect.map(|v| v as f32));
    let p = ui.input(|i| if i.pointer.primary_down() { i.pointer.press_origin() } else { i.pointer.hover_pos() });
    p.is_some_and(|p| [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()].iter().any(|c| c.distance(p) < 8.0))
}

/// What a drag on a paragraph box takes hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    Move,
    /// The end of the box its baseline starts from, or the one it runs to, dragged to rewrap the
    /// paragraph (the left and right edges of upright text).
    Start,
    End,
}

/// A paragraph box being dragged: moved, or (from a handle on its left or right edge) resized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockDrag {
    page: usize,
    block: usize,
    /// A paragraph index belongs to the document generation where the press was resolved.
    generation: u64,
    /// Where the drag started (screen).
    start: Pos2,
    grip: Grip,
}

/// How far an edge grip reaches either side of a box's edge (screen pixels).
const EDGE_REACH: f32 = 6.0;

/// Which way a paragraph's baseline runs on screen, as a unit vector: its angle in user space
/// turned by the page's `/Rotate` and the view's rotation. Within half a degree of an axis it is
/// that axis, so upright text keeps exactly horizontal handles.
fn baseline_dir(xf: &PageXform, info: &DocInfo, page: usize, block: &cleonpdf_engine::TextBlock) -> Vec2 {
    let (sin, cos) = block.rotation.to_radians().sin_cos();
    let [x0, y0, x1, y1] = block.rect;
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let at = |x: f64, y: f64| xf.user_rect(info, page, [x as f32, y as f32, x as f32, y as f32]).min;
    let d = at(cx + 100.0 * cos, cy + 100.0 * sin) - at(cx, cy);
    let n = d.length();
    if !(n.is_finite() && n > 1e-3) {
        return Vec2::X;
    }
    let u = d / n;
    // sin 0.5° ≈ 0.0087
    if u.y.abs() < 0.0087 {
        Vec2::new(u.x.signum(), 0.0)
    } else if u.x.abs() < 0.0087 {
        Vec2::new(0.0, u.y.signum())
    } else {
        u
    }
}

/// How far the line through `b`'s centre along `u` runs before it leaves `b` (half the box's
/// length along the baseline, for a box whose sides follow it).
fn half_length(b: Rect, u: Vec2) -> f32 {
    let tx = if u.x.abs() > 1e-6 { b.width() / 2.0 / u.x.abs() } else { f32::INFINITY };
    let ty = if u.y.abs() > 1e-6 { b.height() / 2.0 / u.y.abs() } else { f32::INFINITY };
    let t = tx.min(ty);
    if t.is_finite() { t.max(0.0) } else { 0.0 }
}

/// The rewrap handles of a paragraph box whose baseline runs along `u` on screen: where the line
/// through its centre along the baseline leaves it, at the start and at the end (the left and right
/// edges of upright text).
fn width_handles(b: Rect, u: Vec2) -> [Rect; 2] {
    let t = half_length(b, u);
    let flat = u.x.abs() >= u.y.abs();
    let len = (if flat { b.height() } else { b.width() } * 0.5).clamp(14.0, 28.0);
    let size = if flat { egui::vec2(7.0, len) } else { egui::vec2(len, 7.0) };
    [b.center() - u * t, b.center() + u * t].map(|c| Rect::from_center_size(c, size))
}

/// The end of `b` that `p` grabs, for a baseline running along `u`: anywhere across the box,
/// within reach of where the baseline leaves it. A short box keeps its middle for moving.
fn edge_at(b: Rect, u: Vec2, p: Pos2) -> Option<Grip> {
    if u == Vec2::ZERO || !b.expand(EDGE_REACH).contains(p) {
        return None;
    }
    let half = half_length(b, u);
    let s = (p - b.center()).dot(u);
    let inside = EDGE_REACH.min(half / 2.0);
    let (ds, de) = (s + half, half - s);
    match (ds >= -EDGE_REACH && ds <= inside, de >= -EDGE_REACH && de <= inside) {
        (true, true) if ds <= de => Some(Grip::Start),
        (_, true) => Some(Grip::End),
        (true, false) => Some(Grip::Start),
        _ => None,
    }
}

/// The topmost box under `p` and what it grabs there; `dirs` are the boxes' baselines on screen.
fn grab_at(boxes: &[Rect], dirs: &[Vec2], p: Pos2) -> Option<(usize, Grip)> {
    boxes.iter().enumerate().rev().find_map(|(i, b)| match edge_at(*b, dirs.get(i).copied().unwrap_or(Vec2::X), p) {
        Some(g) => Some((i, g)),
        None => b.contains(p).then_some((i, Grip::Move)),
    })
}

/// `b` with the side that `u` points to moved `by` pixels along `u` (outward when positive).
fn stretch(b: Rect, u: Vec2, by: f32) -> Rect {
    let dv = u * by;
    let (mut min, mut max) = (b.min, b.max);
    if u.x > 0.0 {
        max.x += dv.x;
    } else {
        min.x += dv.x;
    }
    if u.y > 0.0 {
        max.y += dv.y;
    } else {
        min.y += dv.y;
    }
    Rect::from_two_pos(min, max)
}

/// The resize cursor for a baseline running along `u` on screen.
fn resize_cursor(u: Vec2) -> egui::CursorIcon {
    if u.y.abs() < 0.0087 {
        egui::CursorIcon::ResizeHorizontal
    } else if u.x.abs() < 0.0087 {
        egui::CursorIcon::ResizeVertical
    } else if u.x * u.y > 0.0 {
        egui::CursorIcon::ResizeNwSe
    } else {
        egui::CursorIcon::ResizeNeSw
    }
}

/// A paragraph's length along its baseline in user space: its box's corners projected onto the
/// baseline (its width when upright; exact at quarter turns, as the engine measures it).
fn along_length(block: &cleonpdf_engine::TextBlock) -> f64 {
    let [x0, y0, x1, y1] = block.rect;
    let (sin, cos) = block.rotation.to_radians().sin_cos();
    let (lo, hi) = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
        .iter()
        .map(|(x, y)| x * cos + y * sin)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    hi - lo
}

/// What a right-click on a selected image asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ImageAction {
    Replace(usize, usize),
    Save(usize, usize),
    Copy(usize, usize),
    CopyFile(usize, usize),
}

fn user_box(xf: &PageXform, info: &DocInfo, page: usize, r: Rect) -> [f64; 4] {
    let (u, v) = (user_point(xf, info, page, r.min), user_point(xf, info, page, r.max));
    [u[0].min(v[0]), u[1].min(v[1]), u[0].max(v[0]), u[1].max(v[1])]
}

/// A screen point in the page's user space.
fn user_point(xf: &PageXform, info: &DocInfo, page: usize, p: Pos2) -> [f64; 2] {
    let a = xf.screen_to_view(p);
    let u = info.pages[page].view_to_user(a.0, a.1);
    [f64::from(u[0]), f64::from(u[1])]
}

/// Images on a page: select, move, resize, right-click. Returns `true` when the pointer was used.
#[allow(clippy::too_many_arguments)]
pub(crate) fn image_input(
    ui: &egui::Ui,
    resp: &egui::Response,
    xf: &PageXform,
    page: usize,
    info: &DocInfo,
    images: &[cleonpdf_engine::PageImage],
    view: &mut DocView,
    action: &mut Option<ImageAction>,
    allow_interaction: bool,
) -> bool {
    let boxes: Vec<Rect> = images.iter().map(|im| im.visible_rect.map_or(Rect::NOTHING, |r| xf.user_rect(info, page, r.map(|v| v as f32)))).collect();
    let painter = ui.painter();
    let hover_pos = ui.input(|i| i.pointer.hover_pos());
    let image_contains = |index: usize, point: Pos2| {
        let (x, y) = xf.screen_to_view(point);
        let Some(p) = info.pages.get(page) else { return false };
        let user = p.view_to_user(x, y);
        images.get(index).is_some_and(|im| im.contains(user.map(f64::from)))
    };
    let selected = view.image_selection.as_ref().filter(|s| s.page == page).map(|s| s.index).filter(|i| *i < boxes.len());
    let dragging = view.image_selection.as_ref().is_some_and(|s| s.drag.is_some());
    // Few images: faint outlines for all of them, as before. Many: only the selected and
    // hovered boxes, so a ~1000-image CAD page stays interactive in Edit text & images.
    // Fully clipped placements (empty visible frames) get no outline.
    let faint_all = boxes.len() <= MAX_OUTLINES;
    if faint_all {
        for b in boxes.iter().filter(|b| b.is_positive()) {
            painter.rect_stroke(*b, CornerRadius::ZERO, Stroke::new(0.75, ACCENT.gamma_multiply(0.35)), egui::StrokeKind::Outside);
        }
    }
    let hovered_box = hover_pos.and_then(|p| boxes.iter().enumerate().rposition(|(i, b)| b.is_positive() && b.contains(p) && image_contains(i, p)));
    if !faint_all {
        for i in selected.into_iter().chain(hovered_box.filter(|h| Some(*h) != selected)) {
            if let Some(b) = boxes.get(i).filter(|b| b.is_positive()) {
                painter.rect_stroke(*b, CornerRadius::ZERO, Stroke::new(0.75, ACCENT.gamma_multiply(0.35)), egui::StrokeKind::Outside);
            }
        }
    }
    for i in selected.into_iter().chain(hovered_box).collect::<Vec<_>>() {
        let Some(b) = boxes.get(i).copied().filter(|b| b.is_positive()) else { continue };
        if selected == Some(i) {
            // The selected frame and handles are drawn below (or the drag preview instead).
            if !dragging {
                painter.rect_filled(b, CornerRadius::ZERO, ACCENT.gamma_multiply(0.04));
            }
        } else {
            painter.rect_stroke(b, CornerRadius::ZERO, Stroke::new(1.5, ACCENT.gamma_multiply(0.7)), egui::StrokeKind::Outside);
        }
    }
    // The selected image: frame, corner handles, dragging.
    if let Some(i) = selected.filter(|i| boxes.get(*i).is_some_and(|b| b.is_positive())) {
        let b = boxes[i];
        let corners = [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()];
        let handles = |rect: Rect| {
            for c in [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()] {
                painter.rect(
                    Rect::from_center_size(c, egui::vec2(8.0, 8.0)),
                    CornerRadius::ZERO,
                    Color32::WHITE,
                    Stroke::new(1.0, ACCENT),
                    egui::StrokeKind::Middle,
                );
            }
        };
        if view.image_selection.as_ref().is_some_and(|s| s.drag.is_none()) {
            painter.rect_stroke(b, CornerRadius::ZERO, Stroke::new(1.5, ACCENT), egui::StrokeKind::Outside);
            handles(b);
        }
        if allow_interaction && let Some(corner) = hover_pos.and_then(|p| corners.iter().position(|c| c.distance(p) < 8.0)) {
            ui.ctx().set_cursor_icon(if matches!(corner, 0 | 3) { egui::CursorIcon::ResizeNwSe } else { egui::CursorIcon::ResizeNeSw });
        }
        let origin = ui.input(|i| i.pointer.press_origin());
        if allow_interaction
            && resp.drag_started()
            && let Some(o) = origin
        {
            let corner = corners.iter().position(|c| c.distance(o) < 8.0);
            if corner.is_some() || image_contains(i, o) {
                let opposite = corner.map(|k| corners[3 - k]);
                if let Some(s) = view.image_selection.as_mut() {
                    s.drag = Some((o, opposite));
                }
            }
        }
        if let Some((start, opposite)) = view.image_selection.as_ref().and_then(|s| s.drag)
            && let Some(p) = hover_pos
        {
            let preview = match opposite {
                // Resize from the opposite corner, keeping the aspect ratio.
                Some(fixed) => {
                    let (w0, h0) = (b.width().max(1.0), b.height().max(1.0));
                    // Use the axis with the larger relative pointer change. Taking the maximum
                    // absolute size freezes shrinking when the other axis hasn't moved. Measure
                    // from the press point so grabbing a handle off-centre cannot cause a jump.
                    let horizontal = (p.x - start.x) * (start.x - fixed.x).signum() / w0;
                    let vertical = (p.y - start.y) * (start.y - fixed.y).signum() / h0;
                    let delta = if horizontal.abs() > vertical.abs() { horizontal } else { vertical };
                    let k = (1.0 + delta).max(0.05);
                    let (w, h) = (w0 * k, h0 * k);
                    let x = if start.x < fixed.x { fixed.x - w } else { fixed.x };
                    let y = if start.y < fixed.y { fixed.y - h } else { fixed.y };
                    Rect::from_min_size(Pos2::new(x, y), egui::vec2(w, h))
                }
                None => b.translate(p - start),
            };
            // Move/resize the full placement by the visible frame's change. The engine
            // transforms an isolated crop together with its image, preserving its contents.
            let raw = images.get(i).map_or(b, |im| xf.user_rect(info, page, im.rect.map(|v| v as f32)));
            // A zero-width or zero-height visible frame (or a degenerate ratio) keeps the
            // placement's scale instead of producing inf/NaN.
            let ratio = |new: f32, old: f32| if old.abs() > 1e-3 && (new / old).is_finite() { new / old } else { 1.0 };
            let factor = egui::vec2(ratio(preview.width(), b.width()), ratio(preview.height(), b.height()));
            let target = Rect::from_min_max(preview.min + (raw.min - b.min) * factor, preview.min + (raw.max - b.min) * factor);
            let visible = preview.intersect(xf.rect);
            if visible.is_positive() {
                painter.rect_filled(visible, CornerRadius::ZERO, ACCENT.gamma_multiply(0.04));
                painter.rect_stroke(visible, CornerRadius::ZERO, Stroke::new(1.5, ACCENT), egui::StrokeKind::Outside);
                handles(preview);
            }
            if resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
                if let Some(s) = view.image_selection.as_mut() {
                    s.drag = None;
                }
                if preview != b {
                    view.pending_edit =
                        Some(Edit::EditPageImage { page, index: i, change: cleonpdf_engine::ImageEdit::Move(user_box(xf, info, page, target)) });
                }
            }
            ui.ctx().set_cursor_icon(match opposite {
                Some(fixed) if (start.x - fixed.x) * (start.y - fixed.y) < 0.0 => egui::CursorIcon::ResizeNeSw,
                Some(_) => egui::CursorIcon::ResizeNwSe,
                None => egui::CursorIcon::Grabbing,
            });
            return true;
        }
        if allow_interaction
            && ui.input(|inp| inp.key_pressed(egui::Key::Delete) || inp.key_pressed(egui::Key::Backspace))
            && !ui.ctx().egui_wants_keyboard_input()
        {
            view.image_selection = None;
            view.pending_edit = Some(Edit::EditPageImage { page, index: i, change: cleonpdf_engine::ImageEdit::Delete });
            return true;
        }
    }
    if !allow_interaction {
        return false;
    }
    let Some(p) = hover_pos.filter(|p| xf.rect.contains(*p)) else { return false };
    let Some(hit) = boxes.iter().enumerate().rposition(|(i, b)| b.contains(p) && image_contains(i, p)) else { return false };
    if selected != Some(hit) {
        painter.rect_stroke(boxes[hit], CornerRadius::ZERO, Stroke::new(1.5, ACCENT.gamma_multiply(0.7)), egui::StrokeKind::Outside);
    }
    let Some(b) = boxes.get(hit).copied() else { return false };
    let corner = [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()].iter().position(|c| c.distance(p) < 8.0);
    ui.ctx().set_cursor_icon(match (selected == Some(hit), corner) {
        (true, Some(0 | 3)) => egui::CursorIcon::ResizeNwSe,
        (true, Some(_)) => egui::CursorIcon::ResizeNeSw,
        (true, None) => egui::CursorIcon::Move,
        _ => egui::CursorIcon::PointingHand,
    });
    if resp.clicked() || resp.secondary_clicked() {
        view.image_selection = Some(ImageSelection { page, index: hit, drag: None });
    }
    if selected == Some(hit) {
        resp.context_menu(|ui| {
            use cleonpdf_engine::ImageEdit as E;
            let items: [(&str, Option<E>); 4] = [
                (tl!("Rotate Clockwise"), Some(E::Rotate(1))),
                (tl!("Rotate Counterclockwise"), Some(E::Rotate(3))),
                (tl!("Flip Horizontal"), Some(E::Flip { horizontal: true })),
                (tl!("Flip Vertical"), Some(E::Flip { horizontal: false })),
            ];
            for (label, change) in items {
                if ui.button(label).clicked() {
                    view.pending_edit = change.map(|c| Edit::EditPageImage { page, index: hit, change: c });
                    ui.close();
                }
            }
            let raster = images.get(hit).is_some_and(|image| !image.is_form);
            if ui.add_enabled(raster, egui::Button::new(tl!("Replace Image…"))).clicked() {
                *action = Some(ImageAction::Replace(page, hit));
                ui.close();
            }
            if ui.add_enabled(raster, egui::Button::new(tl!("Save Image As…"))).clicked() {
                *action = Some(ImageAction::Save(page, hit));
                ui.close();
            }
            // Copying also finds the picture inside grouped Form artwork.
            if ui.button(tl!("Copy Image")).clicked() {
                *action = Some(ImageAction::Copy(page, hit));
                ui.close();
            }
            if ui.button(tl!("Copy Image in Original Format")).clicked() {
                *action = Some(ImageAction::CopyFile(page, hit));
                ui.close();
            }
            ui.separator();
            if ui.button(tl!("Delete")).clicked() {
                view.image_selection = None;
                view.pending_edit = Some(Edit::EditPageImage { page, index: hit, change: E::Delete });
                ui.close();
            }
        });
    }
    true
}

/// Lines and their screen boxes for a page; hover outlines, click opens the editor. Returns
/// `true` when the pointer was used.
#[allow(clippy::too_many_arguments)]
pub(crate) fn page_input(
    ui: &egui::Ui,
    resp: &egui::Response,
    xf: &PageXform,
    page: usize,
    doc: &cleonpdf_engine::Document,
    lines: &[cleonpdf_engine::TextBlock],
    view: &mut DocView,
    allow_interaction: bool,
) -> bool {
    let info = &doc.info;
    if view.block_drag.is_some_and(|d| d.generation != doc.edit_generation()) {
        view.block_drag = None;
        return true;
    }
    let boxes: Vec<Rect> = lines.iter().map(|l| xf.user_rect(info, page, l.rect.map(|v| v as f32)).expand(2.0)).collect();
    let painter = ui.painter();
    let active = view.line_editor.as_ref().filter(|e| e.page == page).map(|e| e.block);
    for (i, b) in boxes.iter().enumerate() {
        if active != Some(i) {
            painter.rect_stroke(*b, CornerRadius::same(2), Stroke::new(0.75, ACCENT.gamma_multiply(0.35)), egui::StrokeKind::Outside);
        }
    }
    if !allow_interaction {
        return false;
    }
    // Each paragraph's handles sit where its own baseline leaves its box on screen, so turned
    // text (or text on a turned page) rewraps along the way it reads.
    // Vertical text has no rewrap handles (its column length can't be chosen yet): no direction.
    let dirs: Vec<Vec2> = lines.iter().map(|l| if l.vertical { Vec2::ZERO } else { baseline_dir(xf, info, page, l) }).collect();
    let dir = |i: usize| dirs.get(i).copied().unwrap_or(Vec2::X);
    let draw_handles = |b: Rect, u: Vec2| {
        if u == Vec2::ZERO {
            return;
        }
        for h in width_handles(b, u) {
            painter.rect(h, CornerRadius::same(2), Color32::WHITE, Stroke::new(1.0, ACCENT), egui::StrokeKind::Middle);
        }
    };
    // A drag in progress: the box follows the pointer (or the grabbed edge does); releasing applies it.
    if let Some(d) = view.block_drag.filter(|d| d.page == page)
        && let (Some(b), Some(l)) = (boxes.get(d.block).copied(), lines.get(d.block))
    {
        let p = ui.input(|i| i.pointer.interact_pos()).unwrap_or(d.start);
        let u = dir(d.block);
        // How far the pointer went along the baseline, and how far the grabbed end grows outward
        // (never leaving the box shorter than 12 pixels).
        let along = (p - d.start).dot(u);
        let shortest = 12.0 - 2.0 * half_length(b, u);
        let growth = match d.grip {
            Grip::Move => 0.0,
            Grip::Start => (-along).max(shortest),
            Grip::End => along.max(shortest),
        };
        let preview = match d.grip {
            Grip::Move => b.translate(p - d.start),
            Grip::Start => stretch(b, -u, growth),
            Grip::End => stretch(b, u, growth),
        };
        painter.rect_stroke(preview, CornerRadius::same(2), Stroke::new(1.5, ACCENT), egui::StrokeKind::Outside);
        let resizing = d.grip != Grip::Move;
        if resizing {
            draw_handles(preview, u);
        }
        ui.ctx().set_cursor_icon(if resizing { resize_cursor(u) } else { egui::CursorIcon::Grabbing });
        if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
            view.block_drag = None;
            let (from, to) = (user_box(xf, info, page, b), user_box(xf, info, page, preview));
            let edit = if resizing {
                // The growth in user space, along the paragraph's own baseline, added to its
                // length there. A moved start (the left edge of upright text) moves the paragraph
                // with it.
                let c = b.center();
                let (a, z) = (user_point(xf, info, page, c), user_point(xf, info, page, c + u * growth));
                let grown = (z[0] - a[0]).hypot(z[1] - a[1]).copysign(f64::from(growth));
                let width = along_length(l) + grown;
                let shift = if d.grip == Grip::Start {
                    let s = user_point(xf, info, page, c - u * growth);
                    [s[0] - a[0], s[1] - a[1]]
                } else {
                    [0.0, 0.0]
                };
                let style = cleonpdf_engine::BlockStyle { width: Some(width), offset: (shift != [0.0, 0.0]).then_some(shift), ..Default::default() };
                Edit::EditTextBlock { page, block: d.block, text: l.text.clone(), style }
            } else {
                // Translation must keep the selected source operators. Rewriting unchanged text
                // would also remove unrelated paragraphs that now overlap this one (#594).
                Edit::MoveObjects {
                    page,
                    objects: vec![ObjectTarget { kind: ObjectKind::Text, index: d.block }],
                    offset: [to[0] - from[0], to[1] - from[1]],
                }
            };
            if preview != b {
                view.pending_edit = Some(edit);
            }
        }
        return true;
    }
    // Dragging a box (not while a paragraph is open for typing) moves it; from an edge, resizes it.
    // What it grabs comes from where the button went down, not where the pointer is now: egui
    // only calls it a drag once the pointer has moved a few pixels (or been held a moment), and a
    // quick flick has left the edge by then.
    if resp.drag_started()
        && active.is_none()
        && let Some(o) = ui.input(|i| i.pointer.press_origin())
        && let Some((block, grip)) = grab_at(&boxes, &dirs, o)
    {
        view.block_drag = Some(BlockDrag { page, block, generation: doc.edit_generation(), start: o, grip });
        return true;
    }
    let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|p| xf.rect.contains(*p)) else { return false };
    let Some((hit, grip)) = grab_at(&boxes, &dirs, p) else { return false };
    if active != Some(hit) {
        painter.rect_stroke(boxes[hit], CornerRadius::same(2), Stroke::new(1.5, ACCENT), egui::StrokeKind::Outside);
    }
    let on_edge = active.is_none() && grip != Grip::Move;
    if active.is_none() {
        draw_handles(boxes[hit], dir(hit));
    }
    ui.ctx().set_cursor_icon(if on_edge { resize_cursor(dir(hit)) } else { egui::CursorIcon::Text });
    if resp.clicked() {
        view.image_selection = None;
        let l = &lines[hit];
        let source_lines = doc.text_lines(page);
        let text = l.editor_text.clone();
        // Screen pixels per point, from the box's width.
        let scale = (boxes[hit].width() - 4.0) / ((l.rect[2] - l.rect[0]).max(1.0) as f32);
        // How far the editor box may grow: a single-line paragraph's rewrite grows to the
        // page's right edge, a multi-line paragraph rewraps to its own width.
        let right = xf.rect.right().min(view.viewport_rect().right()) - 6.0;
        let max_width = if l.rows.len() == 1 { (right - boxes[hit].left()).max(boxes[hit].width()) } else { boxes[hit].width() };
        view.line_editor = Some(LineEditor {
            selection: None,
            font_resource: None,
            page,
            block: hit,
            text: text.clone(),
            original: text,
            rect: boxes[hit],
            source_rect: l.rect.map(|v| v as f32),
            columns: None,
            multiline: l.rows.len() > 1,
            source: Some((l.clone(), source_lines)),
            fonts: install_source_fonts(ui.ctx(), doc, page),
            overflow: false,
            max_width,
            size: (l.size as f32 * scale).clamp(8.0, 72.0),
            focus: true,
            look: look_of(l),
            look0: look_of(l),
            extras: Extras::default(),
            extras0: Extras::default(),
        });
    }
    true
}

/// One TextEdit lays out all source runs; its caret and selection span the whole region.
pub(crate) fn install_source_fonts(ctx: &egui::Context, doc: &cleonpdf_engine::Document, page: usize) -> BTreeMap<String, String> {
    let programs = doc.text_editor_fonts(page);
    let mut definitions = ctx.fonts(|f| f.definitions().clone());
    // Only the current editor's document fonts live in the atlas. Never accumulate the
    // programs of previously opened files or add them to the interface's default families.
    definitions.font_data.retain(|name, _| !name.starts_with("pdf-source-"));
    definitions.families.retain(|family, _| !matches!(family, FontFamily::Name(name) if name.starts_with("pdf-source-")));
    let mut families = BTreeMap::new();
    for (index, program) in programs.iter().enumerate() {
        let name = format!("pdf-source-{index}");
        definitions.font_data.insert(name.clone(), Arc::new(egui::FontData::from_owned(program.bytes.clone())));
        families.insert(program.resource.clone(), name);
    }
    for program in &programs {
        let Some(name) = families.get(&program.resource) else { continue };
        // Word-created PDFs often split one face into several subsets. Use all of the
        // document's matching subsets before falling back for newly inserted characters.
        let mut stack = vec![name.clone()];
        stack.extend(
            programs
                .iter()
                .filter(|p| {
                    cleonpdf_fonts::embedding::face_key(&p.face) == cleonpdf_fonts::embedding::face_key(&program.face)
                        && p.resource != program.resource
                })
                .filter_map(|p| families.get(&p.resource).cloned()),
        );
        if let Some(fallback) = definitions.families.get(&FontFamily::Proportional) {
            stack.extend(fallback.iter().cloned());
        }
        definitions.families.insert(FontFamily::Name(name.clone().into()), stack);
    }
    if !families.is_empty() {
        ctx.set_fonts(definitions);
    }
    families
}

fn editor_job(ctx: &egui::Context, ed: &LineEditor, text: &str, scale: f32, width: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    // An unchanged PDF row already has an authoritative line break. Do not rewrap it
    // because font rounding or a fallback face measures a fraction of a pixel wider.
    job.wrap.max_width = if text == ed.original && ed.look == ed.look0 && ed.extras == ed.extras0 { f32::INFINITY } else { width };
    if let Some((block, lines)) = &ed.source {
        let lefts: Vec<_> = block.rows.iter().filter_map(|r| r.first().and_then(|i| lines.get(*i)).map(|l| l.rect[0])).collect();
        let left_span = lefts.iter().copied().fold(f64::NEG_INFINITY, f64::max) - lefts.iter().copied().fold(f64::INFINITY, f64::min);
        let centered = block.rows.len() > 1
            && left_span > block.size * 0.5
            && block.rows.iter().all(|row| {
                let rect = row
                    .iter()
                    .filter_map(|i| lines.get(*i))
                    .map(|l| l.rect)
                    .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
                rect.is_some_and(|r| ((r[0] + r[2] - block.rect[0] - block.rect[2]) / 2.0).abs() < block.size)
            });
        if centered {
            job.halign = egui::Align::Center;
        }
        for (range, index) in block.edited_spans(text) {
            let Some(line) = lines.get(index) else { continue };
            let mut look = source_look(&line.base_font, line.size, line.color, line.bold, line.italic);
            look.size = line.size;
            if ed.look.family != ed.look0.family {
                look.family = ed.look.family;
            }
            if ed.look.bold != ed.look0.bold {
                look.bold = ed.look.bold;
            }
            if ed.look.italic != ed.look0.italic {
                look.italic = ed.look.italic;
            }
            if ed.look.color != ed.look0.color {
                look.color = ed.look.color;
            }
            if ed.look.size != ed.look0.size {
                look.size = ed.look.size;
            }
            let mut font = editor_font(&look, (look.size as f32 * scale).clamp(1.0, 300.0));
            let original_face = ed.look.family == ed.look0.family && ed.look.bold == ed.look0.bold && ed.look.italic == ed.look0.italic;
            let embedded = original_face && ed.fonts.contains_key(&line.font);
            if embedded && let Some(name) = ed.fonts.get(&line.font) {
                font.family = FontFamily::Name(name.clone().into());
            }
            let native_width = ctx.fonts_mut(|f| f.layout_no_wrap(line.text.clone(), font.clone(), Color32::BLACK).size().x);
            // A line turned in user space has a box that is not its length along the baseline (at
            // 90° its width is the text's height): at a quarter turn its length is the box's other
            // side; at any other angle there is no fit, natural advances.
            let length = run_length(line.rect, block.rotation);
            let target_width = (length.unwrap_or(0.0) * look.size / line.size.max(0.01)) as f32 * scale;
            let spacing = if original_face && length.is_some() {
                (target_width - native_width) / line.text.chars().count().saturating_sub(1).max(1) as f32
            } else {
                0.0
            };
            job.append(
                text.get(range).unwrap_or_default(),
                0.0,
                egui::TextFormat {
                    font_id: font,
                    extra_letter_spacing: spacing + ed.extras.char_spacing as f32 * scale,
                    color: color32(look.color),
                    italics: look.italic && !embedded,
                    ..Default::default()
                },
            );
        }
    } else {
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id: editor_font(&ed.look, ed.size),
                color: color32(ed.look.color),
                italics: ed.look.italic,
                ..Default::default()
            },
        );
    }
    job
}

/// Align the editable galley's baselines to the source rows instead of egui's interface
/// leading. Glyphs, meshes, caret and selection receive the same transform.
fn editor_galley(ctx: &egui::Context, ed: &LineEditor, text: &str, scale: f32, width: f32) -> Arc<egui::Galley> {
    let mut job = editor_job(ctx, ed, text, scale, width);
    let centered = job.halign == egui::Align::Center;
    job.halign = egui::Align::LEFT;
    let mut galley = ctx.fonts_mut(|fonts| fonts.layout_job(job));
    let Some((block, lines)) = &ed.source else { return galley };
    // Rows of text turned in user space are not rows down user space's y (also on a landscape
    // page whose /Rotate makes them read upright), so the galley keeps its own leading.
    if turned(block, 0) {
        return galley;
    }
    let sources: Vec<_> = block
        .rows
        .iter()
        .filter_map(|row| {
            let first = row.first().and_then(|i| lines.get(*i))?;
            let rect = row
                .iter()
                .filter_map(|i| lines.get(*i))
                .map(|l| l.rect)
                .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
            Some((first.baseline()[1], rect))
        })
        .collect();
    let Some((first_baseline, first_rect)) = sources.first().copied() else { return galley };
    let leading = if ed.extras.line_spacing > 0.0 {
        ed.extras.line_spacing * ed.look.size
    } else {
        let fallback = if block.lines.len() == 1 && !text.contains('\n') {
            block.lines.first().and_then(|i| lines.get(*i)).map_or(block.size * 1.2, |line| line.wrap_leading())
        } else {
            block.size * 1.5
        };
        sources.windows(2).map(|r| (r[0].0 - r[1].0).abs()).rfind(|v| *v > 0.0).unwrap_or(fallback)
    };
    let g = Arc::make_mut(&mut galley);
    let mut bounds = Rect::NOTHING;
    let mut meshes = Rect::NOTHING;
    for (index, placed) in g.rows.iter_mut().enumerate() {
        let (last_baseline, last_rect) = sources.last().copied().unwrap_or((first_baseline, first_rect));
        let (baseline, source_rect) = sources
            .get(index)
            .copied()
            .unwrap_or((last_baseline - index.saturating_add(1).saturating_sub(sources.len()) as f64 * leading, last_rect));
        let changed_size = ed.look.size != ed.look0.size;
        let ratio = if changed_size { ed.look.size / ed.look0.size.max(0.01) } else { 1.0 };
        let ascent = (source_rect[3] - sources.get(index).map_or(last_baseline, |s| s.0)) as f32 * scale * ratio as f32;
        let descent = (sources.get(index).map_or(last_baseline, |s| s.0) - source_rect[1]) as f32 * scale * ratio as f32;
        let base_y = (block.rect[3] - baseline) as f32 * scale;
        let row = Arc::make_mut(&mut placed.row);
        placed.pos.y = base_y - ascent;
        placed.pos.x = if centered { (width - row.size.x) / 2.0 } else { (source_rect[0] - block.rect[0]) as f32 * scale };
        for glyph in &mut row.glyphs {
            let dy = ascent - glyph.pos.y;
            glyph.pos.y = ascent;
            glyph.font_ascent = ascent;
            glyph.font_height = ascent + descent;
            glyph.line_height = ascent + descent;
            if !glyph.uv_rect.is_nothing() {
                for vertex in row.visuals.mesh.vertices.iter_mut().skip(glyph.first_vertex as usize).take(4) {
                    vertex.pos.y += dy;
                }
            }
        }
        row.size.y = (ascent + descent).max(1.0);
        row.visuals.mesh_bounds = row.visuals.mesh.vertices.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.pos, v.pos)));
        bounds = bounds.union(Rect::from_min_size(placed.pos, row.size));
        meshes = meshes.union(row.visuals.mesh_bounds.translate(placed.pos.to_vec2()));
    }
    g.rect = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(bounds.right().max(0.0), bounds.bottom().max(0.0)));
    g.mesh_bounds = meshes;
    galley
}

/// Where a paragraph that reads turned on screen is edited: its text laid out upright in a box
/// `size` long and deep, turned `angle` radians clockwise about `centre`, the centre of the
/// paragraph's box, so the draft sits over the text it replaces.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TurnedBox {
    centre: Pos2,
    size: Vec2,
    angle: f32,
}

impl TurnedBox {
    fn turn(v: Vec2, angle: f32) -> Vec2 {
        let (sin, cos) = angle.sin_cos();
        Vec2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
    }

    /// A point of the upright layout (from its top left) on screen.
    fn to_screen(self, local: Vec2) -> Pos2 {
        self.centre + Self::turn(local - self.size / 2.0, self.angle)
    }

    /// A screen point in the upright layout.
    fn to_local(self, p: Pos2) -> Vec2 {
        Self::turn(p - self.centre, -self.angle) + self.size / 2.0
    }

    /// The corners of `r` (in the upright layout) on screen, clockwise as drawn.
    fn corners(self, r: Rect) -> Vec<Pos2> {
        [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].iter().map(|c| self.to_screen(c.to_vec2())).collect()
    }

    /// The screen box around `r` (in the upright layout).
    fn bounds(self, r: Rect) -> Rect {
        Rect::from_points(&self.corners(r))
    }
}

/// The paragraph's turned editing box: centred on its box on screen, as long as it runs along its
/// baseline and as deep as it runs across it, turned the way it reads. `None` when the numbers
/// aren't usable.
fn turned_box(xf: &PageXform, info: &DocInfo, page: usize, block: &cleonpdf_engine::TextBlock, turn: u16) -> Option<(TurnedBox, f32)> {
    let (rect, along) = editing_rect(block, turn)?;
    let r = xf.user_rect(info, page, rect);
    let u = baseline_dir(xf, info, page, block);
    let t = TurnedBox { centre: r.center(), size: r.size(), angle: u.y.atan2(u.x) };
    (t.centre.x.is_finite() && t.centre.y.is_finite() && t.size.x > 0.0 && t.size.y > 0.0 && t.angle.is_finite()).then_some((t, along))
}

/// The selection `range` of `galley` as one rectangle per row, in the galley's own coordinates.
fn selection_rects(galley: &egui::Galley, range: std::ops::Range<usize>) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut first = 0usize;
    for row in &galley.rows {
        let count = row.char_count_excluding_newline().0;
        let last = first.saturating_add(count);
        let (a, b) = (range.start.max(first), range.end.min(last));
        if a < b {
            let x = |i: usize| row.pos.x + row.x_offset(egui::epaint::text::CharIndex(i - first));
            let r = row.rect();
            out.push(Rect::from_min_max(Pos2::new(x(a), r.top()), Pos2::new(x(b), r.bottom())));
        }
        first = last.saturating_add(usize::from(row.ends_with_newline));
    }
    out
}

/// The word around character `at` of `text`: letters, digits and underscores, or `at` alone.
fn word_at(text: &str, at: usize) -> std::ops::Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let at = at.min(chars.len());
    if !chars.get(at).is_some_and(word) && !(at > 0 && chars.get(at - 1).is_some_and(word)) {
        return at..at;
    }
    let mut a = at;
    while a > 0 && chars.get(a - 1).is_some_and(word) {
        a -= 1;
    }
    let mut b = at;
    while chars.get(b).is_some_and(word) {
        b += 1;
    }
    a..b
}

/// How long a line drawn at `rotation` degrees is along its baseline, from its box in user space:
/// its width upright or upside down, its height at a quarter turn; `None` at other angles, where
/// the box doesn't say.
fn run_length(rect: [f64; 4], rotation: f64) -> Option<f64> {
    let quarter = (rotation / 90.0).round();
    if !rotation.is_finite() || (rotation - quarter * 90.0).abs() > 0.5 {
        return None;
    }
    let side = if (quarter as i64).rem_euclid(2) == 0 { rect[2] - rect[0] } else { rect[3] - rect[1] };
    side.is_finite().then_some(side.max(0.0))
}

/// The paragraph reads turned on a page turned `turn` degrees clockwise on screen (by more than
/// half a degree). Text drawn at 90° on a page with `/Rotate 90`, as a landscape page often is,
/// reads upright.
fn turned(block: &cleonpdf_engine::TextBlock, turn: u16) -> bool {
    let shown = (block.rotation - f64::from(turn)).rem_euclid(360.0);
    shown.is_finite() && (0.5..=359.5).contains(&shown)
}

/// Where the inline editor opens for a paragraph that reads turned, in user space, and the
/// paragraph's length along its baseline. It is edited upright on screen, in a box as long as the
/// paragraph runs along its baseline and as deep as it runs across it, centred on its box (the
/// axis-aligned one around the turned text, whose width at 90° is the text's height); the
/// rewrite draws it turned again. With the page turned a quarter on screen, user space's x runs
/// down the screen, so the box's sides swap.
fn editing_rect(block: &cleonpdf_engine::TextBlock, turn: u16) -> Option<([f32; 4], f32)> {
    let [x0, y0, x1, y1] = block.rect;
    let (sin, cos) = block.rotation.to_radians().sin_cos();
    let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)];
    let extent = |f: &dyn Fn(f64, f64) -> f64| {
        let (lo, hi) = corners.iter().map(|(x, y)| f(*x, *y)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
        hi - lo
    };
    let along = along_length(block).max(1.0);
    let across = extent(&|x, y| y * cos - x * sin).max(1.0);
    let (w, h) = if turn % 180 == 90 { (across, along) } else { (along, across) };
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let rect = [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0].map(|v| v as f32);
    (rect.iter().all(|v| v.is_finite()) && along.is_finite()).then_some((rect, along as f32))
}

/// The inline editor; returns the edit once the text is applied.
pub(crate) fn overlay(ctx: &egui::Context, view: &mut DocView, info: &DocInfo) -> Option<Edit> {
    // Clicks outside the document (the Format text panel) keep the paragraph open.
    let outside = ctx.input(|i| i.pointer.latest_pos()).is_some_and(|p| !view.viewport_rect().contains(p));
    let page = view.line_editor.as_ref()?.page;
    let xf = view.page_xform(page)?;
    let hold = view.objects.hold_editor;
    // An OCR word is invisible text over a scan: the textless background still shows the scanned
    // word, so the editor covers it, as the applied edit will.
    let background_ready = view
        .line_editor
        .as_ref()
        .is_some_and(|ed| view.text_background.ready(ed.page, ed.block) && !ed.source.as_ref().is_some_and(|(b, _)| b.invisible));
    let draft_rect = view.text_background.draft_rect.map(|r| xf.user_rect(info, page, r.map(|v| v as f32)));
    let covered: Vec<egui::Rect> = view.text_background.draft_covers.iter().map(|r| xf.user_rect(info, page, r.map(|v| v as f32))).collect();
    let ed = view.line_editor.as_mut()?;
    if hold {
        ed.focus = true;
    }
    // Reproject the source box every frame. The page may have been zoomed, scrolled or rotated
    // while the format panel was open.
    // A font definition becomes active at the start of the next egui pass. Keep the source
    // raster visible until then instead of flashing an unrelated interface face.
    if !ctx.fonts(|f| ed.fonts.values().all(|name| f.definitions().families.contains_key(&FontFamily::Name(name.clone().into())))) {
        ctx.request_repaint();
        return None;
    }
    // How far the page is turned clockwise on screen: its /Rotate and the view's rotation.
    let turn = (info.pages.get(page).map_or(0, |p| p.rotation) + xf.rot) % 360;
    // Vertical text is edited in its columns, upright, over itself.
    if let Some((b, source_lines)) = ed.source.as_ref().filter(|(b, _)| b.vertical) {
        let r = xf.user_rect(info, page, ed.source_rect);
        let (lw, lh) = (ed.source_rect[2] - ed.source_rect[0], ed.source_rect[3] - ed.source_rect[1]);
        // Screen pixels per point (the larger axis: the page may be turned a quarter).
        let scale = (r.width().max(r.height()) / lw.max(lh).max(0.01)).max(0.01);
        ed.size = (ed.look.size as f32 * scale).clamp(1.0, 300.0);
        let pitch = match source_lines.get(b.lines.first().copied().unwrap_or(0)).zip(b.lines.get(1).and_then(|i| source_lines.get(*i))) {
            Some((a, c)) => ((a.baseline()[0] - c.baseline()[0]).abs() as f32 * scale).max(ed.size * 0.5),
            None => ed.size * 1.5,
        };
        ed.columns = Some((pitch, r.width()));
        // A single column grows down to the page's margin; a paragraph keeps its columns' length.
        let length = if b.lines.len() == 1 && ed.has_changes() { (xf.rect.bottom() - r.top() - 36.0 * scale).max(r.height()) } else { r.height() };
        let t = TurnedBox { centre: r.center(), size: r.size().max(egui::vec2(1.0, 1.0)), angle: 0.0 };
        let parts = TurnedParts { background_ready, covered: &covered, outside, hold, source: r, page: xf.rect };
        let done = drawn_overlay(ctx, view.line_editor.as_mut()?, t, scale, &parts, Growth::Columns(length));
        return finish(view, done);
    }
    // Text that reads turned on screen is edited turned, over itself.
    let placed = ed.source.as_ref().filter(|(b, _)| turned(b, turn)).and_then(|(b, _)| turned_box(&xf, info, page, b, turn));
    // Text turned in user space but upright on screen (a landscape page's) is edited over its own
    // box, which is as wide on screen as the text is long.
    let user_turned = ed.source.as_ref().filter(|(b, _)| turned(b, 0)).and_then(|(b, _)| editing_rect(b, 0)).map(|(_, along)| along);
    let source_width = match placed {
        Some((t, along)) => {
            ed.rect = t.bounds(Rect::from_min_size(Pos2::ZERO, t.size));
            ed.max_width = t.size.x;
            let scale = (t.size.x / along.abs().max(0.01)).max(0.01);
            ed.size = (ed.look.size as f32 * scale).clamp(1.0, 300.0);
            let source = xf.user_rect(info, page, ed.source_rect);
            let parts = TurnedParts { background_ready, covered: &covered, outside, hold, source, page: xf.rect };
            let done = drawn_overlay(ctx, view.line_editor.as_mut()?, t, scale, &parts, Growth::Along { end_anchored: false });
            return finish(view, done);
        }
        None => {
            ed.rect = xf.user_rect(info, ed.page, ed.source_rect);
            user_turned.unwrap_or(ed.source_rect[2] - ed.source_rect[0])
        }
    };
    ed.max_width = ed.rect.width();
    let scale = (ed.rect.width() / source_width.abs().max(0.01)).max(0.01);
    ed.size = (ed.look.size as f32 * scale).clamp(1.0, 300.0);
    // Right-to-left script is drawn in display order by the editor itself; a right-to-left line
    // keeps its right edge as it grows, as the rewrite keeps it.
    if crate::drawn_text::has_rtl(&ed.text) {
        let t = TurnedBox { centre: ed.rect.center(), size: ed.rect.size().max(egui::vec2(1.0, 1.0)), angle: 0.0 };
        let parts = TurnedParts { background_ready, covered: &covered, outside, hold, source: ed.rect, page: xf.rect };
        let end_anchored = crate::drawn_text::rtl_base(&ed.text);
        let done = drawn_overlay(ctx, view.line_editor.as_mut()?, t, scale, &parts, Growth::Along { end_anchored });
        return finish(view, done);
    }
    let font = editor_font(&ed.look, ed.size);
    let text_color = color32(ed.look.color);
    let mut done = None;
    egui::Area::new(egui::Id::new("edit-text-line")).order(egui::Order::Foreground).fixed_pos(Pos2::new(ed.rect.left(), ed.rect.top())).show(
        ctx,
        |ui| {
            // The editor opens at the source size. Once text changes, show the real draft
            // extent: single rows grow toward the page edge, paragraphs rewrap at their
            // source width, and the visible frame grows/shrinks vertically with their rows.
            // An OCR phrase (several stretched words on one scanned line) also grows rightwards.
            let single_run = ed.source.as_ref().is_some_and(|(block, _)| block.lines.len() == 1 || block.invisible);
            let width = if !ed.multiline && single_run && !ed.text.contains('\n') && ed.has_changes() {
                let job = editor_job(ui.ctx(), ed, &ed.text, scale, f32::INFINITY);
                let natural = ui.fonts_mut(|f| f.layout_job(job)).size().x;
                natural.max(ed.size * 0.4).min((xf.rect.right() - ed.rect.left() - 36.0 * scale).max(ed.rect.width()))
            } else {
                ed.rect.width().max(1.0)
            };
            ui.set_width(width);
            let measured = editor_galley(ui.ctx(), ed, &ed.text, scale, width);
            ed.overflow = ed.has_changes() && (measured.rect.width() > ed.rect.width() + 1.5 || measured.rect.height() > ed.rect.height() + 1.5);
            let visible = Rect::from_min_size(ed.rect.min, measured.rect.size().max(egui::vec2(1.0, 1.0)));
            // Unsupported source programs use an interface fallback whose glyph advances
            // can differ from the PDF's. Keep every visible row inside the growing frame.
            let live = draft_rect.map_or(visible, |bounds| bounds.union(visible));
            // Text the draft would be drawn over is tinted, and the frame turns the same colour.
            for rect in &covered {
                ui.painter().rect_filled(rect.expand(1.0), CornerRadius::ZERO, COVERS.gamma_multiply(0.25));
                ui.painter().rect_stroke(rect.expand(1.0), CornerRadius::ZERO, Stroke::new(1.0, COVERS), egui::StrokeKind::Outside);
            }
            let frame = if covered.is_empty() { ACCENT } else { COVERS };
            ui.painter().rect_stroke(live.expand(2.0), CornerRadius::ZERO, Stroke::new(1.5, frame), egui::StrokeKind::Outside);
            // White, unless the text is too pale to read on white (white text from a coloured
            // banner, #913): then a dark box, with a caret that shows on it.
            let fill = if background_ready { Color32::TRANSPARENT } else { editor_fill(text_color) };
            // Until the background worker finishes, cover the entire source box, including
            // lines the draft no longer occupies. Shrinking the text must never expose a copy.
            if !background_ready {
                ui.painter().rect_filled(ed.rect.expand(1.0), CornerRadius::ZERO, fill);
            }
            egui::Frame::NONE.fill(fill).show(ui, |ui| {
                // A textless PDF preview keeps its real page background through the transparent editor.
                // The temporary opaque cover uses the shared caret-contrast rule.
                ui.visuals_mut().text_cursor.stroke.color =
                    if background_ready { if luminance(text_color) < 0.5 { Color32::BLACK } else { Color32::WHITE } } else { caret_color_on(fill) };
                let rows = 1;
                let snapshot = ed.clone();
                let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
                    editor_galley(ui.ctx(), &snapshot, text.as_str(), scale, wrap_width)
                };
                let output = egui::TextEdit::multiline(&mut ed.text)
                    .id(egui::Id::new("edit-text-line-input"))
                    .font(font.clone())
                    .margin(egui::Margin::ZERO)
                    .layouter(&mut layouter)
                    .text_color(text_color)
                    .frame(egui::Frame::NONE)
                    .desired_width(width)
                    .desired_rows(rows)
                    .show(ui);
                if let Some(cursor) = output.cursor_range {
                    let selected = cursor.as_sorted_char_range();
                    let byte = |index| ed.text.char_indices().nth(index).map_or(ed.text.len(), |(at, _)| at);
                    ed.selection = (!selected.is_empty()).then(|| byte(selected.start.into())..byte(selected.end.into()));
                }
                let r = output.response;
                if r.changed() {
                    // The next pass measures the updated draft with the Apply/Save rewrite.
                    ctx.request_repaint();
                }
                if ed.focus {
                    r.request_focus();
                    ed.focus = false;
                }
                let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                let apply = ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command);
                if esc {
                    done = Some(false);
                } else if apply || (r.lost_focus() && !outside && !hold) {
                    done = Some(true);
                }
            });
        },
    );
    finish(view, done)
}

/// Close the editor when `done` says so, with the edit if it was applied and changed something.
fn finish(view: &mut DocView, done: Option<bool>) -> Option<Edit> {
    let apply = done?;
    let ed = view.line_editor.take()?;
    let style = ed.style();
    (apply && (ed.text != ed.original || style != cleonpdf_engine::BlockStyle::default())).then_some(Edit::EditTextBlock {
        page: ed.page,
        block: ed.block,
        text: ed.text,
        style,
    })
}

/// How the drawn editor's box grows as its text is retyped.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Growth {
    /// Along the baseline: a single line grows from its start, or from its end when
    /// `end_anchored` (a right-to-left line keeps its right edge).
    Along { end_anchored: bool },
    /// In columns this long (vertical text), new columns to the left.
    Columns(f32),
}

/// What the turned editor needs from the frame besides the editor itself.
struct TurnedParts<'a> {
    background_ready: bool,
    covered: &'a [Rect],
    outside: bool,
    hold: bool,
    /// The paragraph's own box on screen.
    source: Rect,
    /// The page on screen.
    page: Rect,
}

/// How far from `p` (inside `r`) the ray along `u` runs before it leaves `r`; 0 when `p` is
/// outside or `u` has no direction.
fn ray_exit(r: Rect, p: Pos2, u: Vec2) -> f32 {
    if !r.contains(p) {
        return 0.0;
    }
    let along = |lo: f32, hi: f32, at: f32, d: f32| {
        if d > 1e-6 {
            (hi - at) / d
        } else if d < -1e-6 {
            (lo - at) / d
        } else {
            f32::INFINITY
        }
    };
    let t = along(r.left(), r.right(), p.x, u.x).min(along(r.top(), r.bottom(), p.y, u.y));
    if t.is_finite() { t.max(0.0) } else { 0.0 }
}

/// How the drawn editor lays its text out: egui's galley (text without right-to-left script) or
/// the display-order layout of [`crate::drawn_text`].
enum Drawn {
    Galley(Arc<egui::Galley>),
    Bidi(crate::drawn_text::Layout),
    Columns(crate::drawn_text::Columns),
}

impl Drawn {
    fn size(&self) -> Vec2 {
        match self {
            Drawn::Galley(g) => g.rect.size(),
            Drawn::Bidi(l) => l.size,
            Drawn::Columns(c) => c.size,
        }
    }

    fn index_at(&self, local: Vec2) -> usize {
        match self {
            Drawn::Galley(g) => g.cursor_from_pos(local).index.0,
            Drawn::Bidi(l) => l.index_at(local.to_pos2()),
            Drawn::Columns(c) => c.index_at(local.to_pos2()),
        }
    }

    fn caret(&self, index: usize) -> [Pos2; 2] {
        match self {
            Drawn::Galley(g) => {
                let r = g.pos_from_cursor(egui::text::CCursor::new(index));
                [r.left_top(), r.left_bottom()]
            }
            Drawn::Bidi(l) => l.caret(index),
            Drawn::Columns(c) => c.caret(index),
        }
    }

    fn selection(&self, range: std::ops::Range<usize>) -> Vec<Rect> {
        match self {
            Drawn::Galley(g) => selection_rects(g, range),
            Drawn::Bidi(l) => l.selection(range),
            Drawn::Columns(c) => c.selection(range),
        }
    }

    fn paint(&self, painter: &egui::Painter, t: TurnedBox, color: Color32) {
        match self {
            Drawn::Galley(g) => {
                painter.add(egui::epaint::TextShape::new(t.to_screen(Vec2::ZERO), g.clone(), color).with_angle(t.angle));
            }
            Drawn::Bidi(l) => {
                for row in &l.rows {
                    for run in &row.runs {
                        let at = t.to_screen(egui::vec2(run.x, row.top));
                        painter.add(egui::epaint::TextShape::new(at, run.galley.clone(), color).with_angle(t.angle));
                    }
                }
            }
            Drawn::Columns(c) => {
                for (_, _, cells) in &c.columns {
                    for cell in cells {
                        // Each character upright, centred in its cell.
                        let x = cell.rect.center().x - cell.galley.size().x / 2.0;
                        let at = t.to_screen(egui::vec2(x, cell.rect.top()));
                        painter.add(egui::epaint::TextShape::new(at, cell.galley.clone(), color).with_angle(t.angle));
                    }
                }
            }
        }
    }
}

/// Lay `text` out for the drawn editor at `width`: in display order when it holds right-to-left
/// script (in the font of its first span), else as the field does.
fn drawn_layout(ctx: &egui::Context, ed: &LineEditor, text: &str, scale: f32, width: f32) -> Drawn {
    if let Some((pitch, min_width)) = ed.columns {
        // Vertical text: `width` is how long a column runs.
        let format = egui::TextFormat { font_id: editor_font(&ed.look, ed.size), color: color32(ed.look.color), ..Default::default() };
        return Drawn::Columns(crate::drawn_text::columns(ctx, text, &format, width, pitch, min_width));
    }
    if !crate::drawn_text::has_rtl(text) {
        return Drawn::Galley(editor_galley(ctx, ed, text, scale, width));
    }
    let job = editor_job(ctx, ed, text, scale, width);
    let format = job.sections.first().map(|s| s.format.clone()).unwrap_or_else(|| egui::TextFormat {
        font_id: editor_font(&ed.look, ed.size),
        color: color32(ed.look.color),
        ..Default::default()
    });
    Drawn::Bidi(crate::drawn_text::layout(ctx, text, &format, width, crate::drawn_text::rtl_base(text)))
}

/// Edit a paragraph in place with its text drawn by the editor itself: text that reads turned on
/// screen (laid out upright, drawn turned with the paragraph) and text with right-to-left script
/// (laid out in display order, which egui's field doesn't do). The text field is kept for typing
/// (the keyboard, the clipboard and undo) but drawn invisibly over the draft; the draft, the
/// selection and the caret are drawn here, and clicks and drags are mapped back into the layout
/// to place the caret. `end_anchored`: a single line grows from its end backwards (a
/// right-to-left line keeps its right edge), else from its start. Returns whether the editor
/// closes, and if so whether the edit is applied.
fn drawn_overlay(ctx: &egui::Context, ed: &mut LineEditor, t: TurnedBox, scale: f32, parts: &TurnedParts, growth: Growth) -> Option<bool> {
    let id = egui::Id::new("edit-text-line-input");
    let text_color = color32(ed.look.color);
    let font = editor_font(&ed.look, ed.size);
    // A single line grows along its baseline as it is retyped, toward the page edge it runs to,
    // as the rewrite will draw it; a paragraph rewraps at its own length.
    let single_run = ed.source.as_ref().is_some_and(|(block, _)| block.lines.len() == 1);
    let end_anchored = matches!(growth, Growth::Along { end_anchored: true });
    let width = if let Growth::Columns(length) = growth {
        length
    } else if !ed.multiline && single_run && !ed.text.contains('\n') && ed.has_changes() {
        let natural = drawn_layout(ctx, ed, &ed.text, scale, f32::INFINITY).size().x;
        let (start, way) = if end_anchored { (egui::vec2(t.size.x, t.size.y / 2.0), -Vec2::X) } else { (egui::vec2(0.0, t.size.y / 2.0), Vec2::X) };
        let room = ray_exit(parts.page, t.to_screen(start), TurnedBox::turn(way, t.angle)) - 36.0 * scale;
        // A pixel to spare: laid out at exactly its own width, a row can wrap its last word.
        (natural + 1.0).max(ed.size * 0.4).min(room).max(t.size.x)
    } else {
        t.size.x.max(1.0)
    };
    // The box grows from the end it is anchored at; its top stays. Columns grow to the left of
    // the first one, which stays where it was.
    let t = if matches!(growth, Growth::Columns(_)) {
        let size = drawn_layout(ctx, ed, &ed.text, scale, width).size().max(t.size);
        let top_right = t.to_screen(egui::vec2(t.size.x, 0.0));
        TurnedBox { centre: top_right + egui::vec2(-size.x / 2.0, size.y / 2.0), size, angle: t.angle }
    } else {
        let along = if end_anchored { t.size.x - width / 2.0 } else { width / 2.0 };
        TurnedBox { centre: t.to_screen(egui::vec2(along, t.size.y / 2.0)), size: egui::vec2(width, t.size.y), angle: t.angle }
    };
    // The field covers the whole frame on screen, so a click anywhere on the draft keeps it open.
    let frame_of = |d: &Drawn| Rect::from_min_size(Pos2::ZERO, d.size().max(egui::vec2(t.size.x, 1.0)));
    let bounds = t.bounds(frame_of(&drawn_layout(ctx, ed, &ed.text, scale, width)));
    ed.rect = bounds;
    // In a right-to-left paragraph the arrow keys move the caret the way they point on screen.
    if crate::drawn_text::rtl_base(&ed.text) {
        ctx.input_mut(|i| {
            for e in &mut i.events {
                if let egui::Event::Key { key, .. } = e {
                    *key = match *key {
                        egui::Key::ArrowLeft => egui::Key::ArrowRight,
                        egui::Key::ArrowRight => egui::Key::ArrowLeft,
                        k => k,
                    };
                }
            }
        });
    }
    let mut done = None;
    let mut range = None;
    egui::Area::new(egui::Id::new("edit-text-line")).order(egui::Order::Foreground).fixed_pos(bounds.min).show(ctx, |ui| {
        // The field takes the keys and keeps the focus while the pointer is on the paragraph,
        // but none of its own drawing shows.
        ui.set_opacity(0.0);
        let snapshot = ed.clone();
        // The invisible field lays out a stand-in with one glyph per character: egui's own
        // layout of right-to-left script does not keep that, and the field counts characters by
        // glyphs.
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
            editor_galley(ui.ctx(), &snapshot, &crate::drawn_text::field_stand_in(text.as_str()), scale, wrap_width)
        };
        let output = egui::TextEdit::multiline(&mut ed.text)
            .id(id)
            .font(font.clone())
            .margin(egui::Margin::ZERO)
            .layouter(&mut layouter)
            .frame(egui::Frame::NONE)
            .desired_width(width)
            .desired_rows(1)
            .min_size(bounds.size())
            .show(ui);
        range = output.cursor_range;
        let r = output.response;
        if r.changed() {
            ctx.request_repaint();
        }
        if ed.focus {
            r.request_focus();
            ed.focus = false;
        }
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let apply = ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command);
        if esc {
            done = Some(false);
        } else if apply || (r.lost_focus() && !parts.outside && !parts.hold) {
            done = Some(true);
        }
        let drawn = drawn_layout(ui.ctx(), ed, &ed.text, scale, width);
        // The field placed the caret by its own layout; place it where the pointer is on the
        // drawn text instead.
        let frame = frame_of(&drawn);
        let anchor = id.with("drawn-anchor");
        let (pressed, down, released, double, at) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.pointer.button_double_clicked(egui::PointerButton::Primary),
                i.pointer.interact_pos(),
            )
        });
        let mut chosen = None;
        if let Some(p) = at {
            let local = t.to_local(p);
            let on_text = frame.expand(2.0).contains(local.to_pos2());
            let here = drawn.index_at(local);
            if double && on_text {
                let w = word_at(&ed.text, here);
                chosen = Some((w.start, w.end));
                ui.data_mut(|d| d.remove::<usize>(anchor));
            } else if pressed && on_text {
                chosen = Some((here, here));
                ui.data_mut(|d| d.insert_temp(anchor, here));
            } else if (down || released)
                && let Some(a) = ui.data(|d| d.get_temp::<usize>(anchor))
            {
                // Also on release, when the field would place the caret again by itself.
                chosen = Some((a, here));
            }
        }
        if !down && !released {
            ui.data_mut(|d| d.remove::<usize>(anchor));
        }
        if let Some((a, b)) = chosen {
            let cursor = |i: usize| egui::text::CCursor::new(i);
            let picked = egui::text::CCursorRange::two(cursor(a), cursor(b));
            if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), id) {
                state.cursor.set_char_range(Some(picked));
                state.store(ui.ctx(), id);
            }
            range = Some(picked);
            if pressed {
                r.request_focus();
            }
        }
        let chars = ed.text.chars().count();
        let sorted = range.map(|c| {
            let (a, b) = (c.primary.index.0.min(chars), c.secondary.index.0.min(chars));
            (a.min(b)..a.max(b), c.primary.index.0.min(chars))
        });
        let byte = |index: usize| ed.text.char_indices().nth(index).map_or(ed.text.len(), |(at, _)| at);
        ed.selection = sorted.as_ref().filter(|(r, _)| !r.is_empty()).map(|(r, _)| byte(r.start)..byte(r.end));
        let tint = ui.visuals().selection.bg_fill;
        paint_drawn(ui.ctx(), t, &drawn, frame, sorted, (text_color, tint, r.has_focus()), parts);
    });
    done
}

/// Draw the drawn editor: the cover over the paragraph, its frame, the selection, the draft and
/// the caret, all turned with the paragraph (not at all when it is upright).
fn paint_drawn(
    ctx: &egui::Context,
    t: TurnedBox,
    drawn: &Drawn,
    frame: Rect,
    range: Option<(std::ops::Range<usize>, usize)>,
    (text_color, tint, focused): (Color32, Color32, bool),
    parts: &TurnedParts,
) {
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("edit-text-turned")));
    let fill = if parts.background_ready { Color32::TRANSPARENT } else { editor_fill(text_color) };
    // Until the background without the old text is ready, cover the paragraph's own box and the
    // draft's, so shrinking the text never shows the old copy.
    if !parts.background_ready {
        painter.rect_filled(parts.source.expand(1.0), CornerRadius::ZERO, fill);
        painter.add(egui::Shape::convex_polygon(t.corners(frame.expand(1.0)), fill, Stroke::NONE));
    }
    for rect in parts.covered {
        painter.rect_filled(rect.expand(1.0), CornerRadius::ZERO, COVERS.gamma_multiply(0.25));
        painter.rect_stroke(rect.expand(1.0), CornerRadius::ZERO, Stroke::new(1.0, COVERS), egui::StrokeKind::Outside);
    }
    let outline = if parts.covered.is_empty() { ACCENT } else { COVERS };
    painter.add(egui::Shape::closed_line(t.corners(frame.expand(2.0)), Stroke::new(1.5, outline)));
    if let Some((selected, _)) = &range {
        for r in drawn.selection(selected.clone()) {
            painter.add(egui::Shape::convex_polygon(t.corners(r), tint, Stroke::NONE));
        }
    }
    drawn.paint(&painter, t, text_color);
    if focused && let Some((_, caret)) = range {
        let [top, bottom] = drawn.caret(caret);
        let colour =
            if parts.background_ready { if luminance(text_color) < 0.5 { Color32::BLACK } else { Color32::WHITE } } else { caret_color_on(fill) };
        painter.line_segment([t.to_screen(top.to_vec2()), t.to_screen(bottom.to_vec2())], Stroke::new(1.5, colour));
    }
}

/// Caret colour that stays visible on a field filled with `fill`: black on light fills, white on dark ones.
pub(crate) fn caret_color_on(fill: Color32) -> Color32 {
    let luma = 299 * u32::from(fill.r()) + 587 * u32::from(fill.g()) + 114 * u32::from(fill.b());
    if luma > 127_500 { Color32::BLACK } else { Color32::WHITE }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_box_maps_points_both_ways() {
        // Turned a quarter counterclockwise, reading up the screen.
        let t = TurnedBox { centre: Pos2::new(100.0, 200.0), size: egui::vec2(80.0, 20.0), angle: -std::f32::consts::FRAC_PI_2 };
        // The upright layout's start (its left middle) is the bottom of the turned box.
        let start = t.to_screen(egui::vec2(0.0, 10.0));
        assert!(start.distance(Pos2::new(100.0, 240.0)) < 1e-3, "{start:?}");
        let end = t.to_screen(egui::vec2(80.0, 10.0));
        assert!(end.distance(Pos2::new(100.0, 160.0)) < 1e-3, "{end:?}");
        // The top of the upright text (its ascenders) is on the left.
        assert!(t.to_screen(egui::vec2(40.0, 0.0)).distance(Pos2::new(90.0, 200.0)) < 1e-3);
        for p in [Pos2::new(93.0, 171.0), Pos2::new(0.0, 0.0), Pos2::new(-50.0, 1e4)] {
            assert!(t.to_screen(t.to_local(p)).distance(p) < 1e-2, "round trip of {p:?}");
        }
        let b = t.bounds(Rect::from_min_size(Pos2::ZERO, t.size));
        assert!((b.width() - 20.0).abs() < 1e-3 && (b.height() - 80.0).abs() < 1e-3, "{b:?}");
        // At 45° the bounds are the turned box's diagonal extent.
        let d = TurnedBox { angle: std::f32::consts::FRAC_PI_4, ..t };
        let db = d.bounds(Rect::from_min_size(Pos2::ZERO, egui::vec2(20.0, 20.0)));
        assert!((db.width() - 20.0 * std::f32::consts::SQRT_2).abs() < 1e-3, "{db:?}");
    }

    #[test]
    fn words_and_selections_in_the_upright_layout() {
        assert_eq!(word_at("Turned line", 2), 0..6);
        assert_eq!(word_at("Turned line", 6), 0..6, "just after a word is still the word");
        assert_eq!(word_at("Turned line", 11), 7..11);
        assert_eq!(word_at("a  b", 2), 2..2, "between spaces, nothing");
        assert_eq!(word_at("", 0), 0..0);
        assert_eq!(word_at("x", 9), 0..1, "past the end clamps");
        let ctx = egui::Context::default();
        let mut rects = Vec::new();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let galley = ui.fonts_mut(|f| f.layout_no_wrap("ab\ncd".into(), FontId::monospace(10.0), Color32::BLACK));
            rects = selection_rects(&galley, 1..4);
            assert!(selection_rects(&galley, 2..2).is_empty());
        });
        out.textures_delta.clear();
        assert_eq!(rects.len(), 2, "one rectangle per row: {rects:?}");
        assert!(rects[0].left() > 0.0 && rects[1].left() == 0.0, "{rects:?}");
    }

    #[test]
    fn upright_boxes_grab_their_left_and_right_edges_as_before() {
        let b = Rect::from_min_max(Pos2::new(100.0, 50.0), Pos2::new(300.0, 80.0));
        assert_eq!(edge_at(b, Vec2::X, Pos2::new(98.0, 52.0)), Some(Grip::Start));
        assert_eq!(edge_at(b, Vec2::X, Pos2::new(305.0, 78.0)), Some(Grip::End));
        assert_eq!(edge_at(b, Vec2::X, Pos2::new(200.0, 50.0)), None, "the top edge isn't a handle");
        assert_eq!(edge_at(b, Vec2::X, Pos2::new(90.0, 65.0)), None, "out of reach");
        // Upside down, the baseline starts on the right.
        assert_eq!(edge_at(b, -Vec2::X, Pos2::new(98.0, 65.0)), Some(Grip::End));
        let [start, end] = width_handles(b, Vec2::X);
        assert_eq!((start.center(), end.center()), (Pos2::new(100.0, 65.0), Pos2::new(300.0, 65.0)));
        assert_eq!(start.size(), egui::vec2(7.0, 15.0));
        // A grown or shrunk end moves only its own side, never past the other.
        assert_eq!(stretch(b, Vec2::X, 20.0), Rect::from_min_max(b.min, Pos2::new(320.0, 80.0)));
        assert_eq!(stretch(b, -Vec2::X, -30.0), Rect::from_min_max(Pos2::new(130.0, 50.0), b.max));
    }

    #[test]
    fn a_turned_box_is_grabbed_where_its_baseline_leaves_it() {
        // Text turned 90° counterclockwise reads up the screen: its baseline starts at the
        // bottom of its tall box and runs to the top.
        let b = Rect::from_min_max(Pos2::new(100.0, 50.0), Pos2::new(120.0, 250.0));
        let up = -Vec2::Y;
        assert_eq!(edge_at(b, up, Pos2::new(110.0, 252.0)), Some(Grip::Start));
        assert_eq!(edge_at(b, up, Pos2::new(101.0, 48.0)), Some(Grip::End));
        assert_eq!(edge_at(b, up, Pos2::new(99.0, 150.0)), None, "its long sides are for moving");
        assert_eq!(grab_at(&[b], &[up], Pos2::new(110.0, 150.0)), Some((0, Grip::Move)));
        let [start, end] = width_handles(b, up);
        assert_eq!((start.center(), end.center()), (Pos2::new(110.0, 250.0), Pos2::new(110.0, 50.0)));
        assert_eq!(start.size(), egui::vec2(14.0, 7.0));
        assert_eq!(resize_cursor(up), egui::CursorIcon::ResizeVertical);
        // Dragging the top end down shortens the box from the top only.
        assert_eq!(stretch(b, up, -40.0), Rect::from_min_max(Pos2::new(100.0, 90.0), b.max));
        // At 45° the handles sit where the diagonal through the centre meets the box.
        let d = Vec2::new(1.0, -1.0).normalized();
        let sq = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(100.0, 100.0));
        let [s, e] = width_handles(sq, d);
        assert!(s.center().distance(Pos2::new(0.0, 100.0)) < 0.01 && e.center().distance(Pos2::new(100.0, 0.0)) < 0.01);
        assert_eq!(edge_at(sq, d, Pos2::new(98.0, 2.0)), Some(Grip::End));
        assert_eq!(half_length(Rect::NOTHING, Vec2::ZERO), 0.0, "no direction, no length");
    }

    #[test]
    fn text_background_is_cached_without_editing_and_released_on_cancel() {
        let mut app = crate::CleonPdfApp::new();
        let bytes = app.session.create_from_text("Preview", "Preview text").unwrap();
        app.open_bytes("preview.pdf", None, bytes.as_ref().clone()).unwrap();
        let doc = app.session.get(app.views[0].id).unwrap();
        let block = doc.text_blocks(0).remove(0);
        let source = doc.bytes.clone();
        let generation = doc.edit_generation();
        let ed = LineEditor {
            selection: None,
            font_resource: None,
            page: 0,
            block: 0,
            text: block.text.clone(),
            original: block.text.clone(),
            rect: Rect::NOTHING,
            source_rect: block.rect.map(|v| v as f32),
            columns: None,
            multiline: block.rows.len() > 1,
            source: None,
            fonts: BTreeMap::new(),
            overflow: false,
            max_width: 400.0,
            size: block.size as f32,
            focus: true,
            look: look_of(&block),
            look0: look_of(&block),
            extras: Extras::default(),
            extras0: Extras::default(),
        };
        let ctx = egui::Context::default();
        let mut background = TextBackground::default();
        for _ in 0..100 {
            background.prepare(&ctx, doc, Some(&ed), 1.0);
            if background.ready(0, 0) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(background.ready(0, 0));
        assert!(!background.pending());
        let texture = background.texture.as_ref().unwrap().id();
        background.prepare(&ctx, doc, Some(&ed), 1.0);
        assert_eq!(background.texture.as_ref().unwrap().id(), texture);
        assert_eq!(doc.bytes, source);
        assert_eq!(doc.edit_generation(), generation);
        assert!(!doc.dirty && doc.can_undo().is_none());
        background.prepare(&ctx, doc, None, 1.0);
        assert!(background.texture.is_none() && background.renderer.is_none());
    }

    #[test]
    fn pale_text_is_edited_on_a_dark_box() {
        // #913: white text from a coloured banner was typed onto a white box and vanished.
        for pale in [Color32::WHITE, Color32::from_rgb(0xFF, 0xFF, 0x00), Color32::from_gray(0xE0), Color32::from_rgb(0xFF, 0xA5, 0x00)] {
            assert_eq!(editor_fill(pale), DARK_EDITOR_FILL, "{pale:?}");
            assert!(contrast(pale, editor_fill(pale)) >= 4.5, "{pale:?} is readable");
        }
        // Ordinary dark or saturated text keeps the white box.
        for dark in [Color32::BLACK, Color32::from_rgb(0x1F, 0x2A, 0x6B), Color32::from_rgb(0xC0, 0x00, 0x00), Color32::from_gray(0x60)] {
            assert_eq!(editor_fill(dark), Color32::WHITE, "{dark:?}");
        }
    }

    #[test]
    fn caret_contrasts_with_its_fill() {
        assert_eq!(caret_color_on(Color32::WHITE), Color32::BLACK);
        assert_eq!(caret_color_on(Color32::from_rgb(0xFF, 0xFF, 0xF4)), Color32::BLACK);
        assert_eq!(caret_color_on(Color32::BLACK), Color32::WHITE);
        assert_eq!(caret_color_on(DARK_EDITOR_FILL), Color32::WHITE);
    }
}
