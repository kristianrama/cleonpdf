//! Remove Hidden Information and Sanitize Document (architecture §11.1, execution plan M8.4).
//!
//! [`scan`] counts what each category would remove; [`remove_hidden`] removes the chosen
//! categories; [`sanitize`] removes all of them. Every removal makes the next save a full
//! rewrite, so the earlier revision (which still holds the data) leaves the file.

use std::collections::HashSet;

use cleonpdf_content::Matrix;
use cleonpdf_cos::{Dict, Document, ObjRef, Object};

use crate::interp::{Mode, Scope, process};
use crate::{RedactError, Report, annots_of, page_streams};

/// The categories of Acrobat's Remove Hidden Information panel that CleonPDF handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hidden {
    /// Document information (`/Info`) and XMP metadata streams.
    Metadata,
    /// Embedded files and file attachment annotations.
    Attachments,
    /// Comments and markup annotations (with their pop-ups).
    Comments,
    /// Interactive form fields (flattened: their appearance stays as page content).
    FormFields,
    /// Text drawn invisibly (render modes 3 and 7) or wholly off the page.
    HiddenText,
    /// Optional content (layers) that is off: its content, then the layers themselves.
    HiddenLayers,
    Bookmarks,
    /// Links, actions (open action, additional actions) and document JavaScript.
    LinksActionsScripts,
    /// Private data of other applications (`/PieceInfo`), and page thumbnails (`/Thumb`), which a
    /// producer stores as a picture of the page as it was.
    PrivateData,
}

pub const HIDDEN: [Hidden; 9] = [
    Hidden::Metadata,
    Hidden::Attachments,
    Hidden::Comments,
    Hidden::FormFields,
    Hidden::HiddenText,
    Hidden::HiddenLayers,
    Hidden::Bookmarks,
    Hidden::LinksActionsScripts,
    Hidden::PrivateData,
];

impl Hidden {
    pub fn label(self) -> &'static str {
        match self {
            Hidden::Metadata => "Metadata",
            Hidden::Attachments => "File attachments",
            Hidden::Comments => "Comments and markups",
            Hidden::FormFields => "Form fields",
            Hidden::HiddenText => "Hidden text",
            Hidden::HiddenLayers => "Hidden layers",
            Hidden::Bookmarks => "Bookmarks",
            Hidden::LinksActionsScripts => "Links, actions and JavaScripts",
            Hidden::PrivateData => "Private data of other applications",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Hidden::Metadata => "metadata",
            Hidden::Attachments => "attachments",
            Hidden::Comments => "comments",
            Hidden::FormFields => "form-fields",
            Hidden::HiddenText => "hidden-text",
            Hidden::HiddenLayers => "hidden-layers",
            Hidden::Bookmarks => "bookmarks",
            Hidden::LinksActionsScripts => "links-actions-scripts",
            Hidden::PrivateData => "private-data",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        HIDDEN.into_iter().find(|h| h.id() == id)
    }
}

fn catalog(doc: &Document) -> Option<(ObjRef, Dict)> {
    let r = doc.root()?;
    Some((r, doc.get(r).as_dict()?.clone()))
}

fn sub(doc: &Document, d: &Dict, key: &[u8]) -> Option<Dict> {
    d.get(key).and_then(|o| doc.resolve(o).as_dict().cloned())
}

/// Entries of a name tree (`/Names` leaves, `/Kids` recursion), bounded against cycles.
fn name_tree_len(doc: &Document, node: &Dict, depth: usize) -> usize {
    if depth > 32 {
        return 0;
    }
    let leaves = node.get(b"Names").and_then(|n| doc.resolve(n).as_array().map(|a| a.len() / 2)).unwrap_or(0);
    let kids = node.get(b"Kids").and_then(|k| doc.resolve(k).as_array().cloned()).unwrap_or_default();
    leaves + kids.iter().filter_map(|k| doc.resolve(k).as_dict().cloned()).map(|k| name_tree_len(doc, &k, depth + 1)).sum::<usize>()
}

fn outline_len(doc: &Document, first: Option<&Object>, depth: usize) -> usize {
    let mut n = 0;
    let mut cur = first.cloned();
    let mut guard = 0;
    while let Some(o) = cur {
        guard += 1;
        if guard > 100_000 || depth > 64 {
            break;
        }
        let Some(d) = doc.resolve(&o).as_dict().cloned() else { break };
        n += 1 + outline_len(doc, d.get(b"First"), depth + 1);
        cur = d.get(b"Next").cloned();
    }
    n
}

/// The most distinct outline items one walk reads, over all levels together.
const OUTLINE_ITEM_BUDGET: usize = 100_000;

/// Takes out the action of outline item `d` when it does more than go to a place in this document
/// (a script, a launch, a web or remote link, a form submission); a jump with an action chained
/// after it (`/Next`) keeps only the jump. Items it links to that are written in place are cleaned
/// the same way, and items that are objects of their own go on `next`. Every link counts, not only
/// `/First` and `/Next`: a damaged outline may reach an item only backwards, and a full save keeps
/// that item too. `items` counts every item cleaned, inline ones included. Returns how many actions
/// went, or `None` past the depth limit or past [`OUTLINE_ITEM_BUDGET`] items. Ported from PdfCraft.
fn clean_outline_item(doc: &Document, d: &mut Dict, next: &mut Vec<ObjRef>, items: &mut usize, depth: usize) -> Option<usize> {
    *items = items.saturating_add(1);
    if depth > MAX_DIRECT_DEPTH || *items > OUTLINE_ITEM_BUDGET {
        return None;
    }
    let mut n = 0usize;
    if let Some(action) = d.get(b"A").and_then(|a| doc.resolve(a).as_dict().cloned()) {
        match (action.name(b"S"), action.get(b"D")) {
            (Some(b"GoTo"), _) if !action.contains(b"Next") => {}
            (Some(b"GoTo"), Some(place)) => {
                let mut jump = Dict::new();
                jump.set(b"S".to_vec(), Object::name("GoTo"));
                jump.set(b"D".to_vec(), place.clone());
                d.set(b"A".to_vec(), Object::Dict(jump));
                n = n.saturating_add(1);
            }
            _ => {
                d.remove(b"A");
                n = n.saturating_add(1);
            }
        }
    }
    for key in [&b"First"[..], b"Last", b"Next", b"Prev", b"Parent"] {
        match d.get_mut(key) {
            Some(Object::Ref(r)) => next.push(*r),
            Some(Object::Dict(kid)) => n = n.saturating_add(clean_outline_item(doc, kid, next, items, depth + 1)?),
            _ => {}
        }
    }
    Some(n)
}

/// [`clean_outline_item`] over the outline from the objects in `next`, after `items` items cleaned
/// already: the outline objects to write back, and how many actions went. Each object is read once;
/// `None` when the outline is larger than [`OUTLINE_ITEM_BUDGET`] items or nests in place past the
/// depth limit, so the removal can't be shown complete.
fn outline_without_actions(doc: &Document, mut next: Vec<ObjRef>, mut items: usize) -> Option<(Vec<(ObjRef, Dict)>, usize)> {
    let (mut out, mut n, mut seen) = (Vec::new(), 0usize, HashSet::new());
    while let Some(r) = next.pop() {
        if !seen.insert(r) {
            continue;
        }
        if seen.len() > OUTLINE_ITEM_BUDGET {
            return None;
        }
        let Some(mut d) = doc.get(r).as_dict().cloned() else { continue };
        let went = clean_outline_item(doc, &mut d, &mut next, &mut items, 0)?;
        if went > 0 {
            out.push((r, d));
            n = n.saturating_add(went);
        }
    }
    Some((out, n))
}

/// How many outline actions Links, actions and JavaScripts would take out ([`clean_outline_item`]).
/// An outline too large or too deep to follow counts as one, so the removal runs and refuses it.
fn outline_action_count(doc: &Document, cat: &Dict) -> usize {
    let (mut next, mut items) = (Vec::new(), 0);
    let n = match cat.get(b"Outlines") {
        Some(Object::Ref(r)) => {
            next.push(*r);
            0
        }
        Some(Object::Dict(o)) => clean_outline_item(doc, &mut o.clone(), &mut next, &mut items, 0).unwrap_or(1),
        _ => return 0,
    };
    n.saturating_add(outline_without_actions(doc, next, items).map_or(1, |(_, went)| went))
}

/// Take from the outline of catalog `cat` every action that does more than go to a place in this
/// document (see [`outline_without_actions`]): bookmarks that stay keep where they go, not what
/// they run. An outline too large or nested too deep to follow is refused, not left half cleaned:
/// neither `cat` nor `doc` changes until the whole outline is cleaned.
fn strip_outline_actions(doc: &mut Document, cat: &mut Dict) -> Result<(), RedactError> {
    let (mut next, mut items) = (Vec::new(), 0);
    let root = match cat.get(b"Outlines") {
        Some(Object::Dict(o)) => {
            let mut o = o.clone();
            clean_outline_item(doc, &mut o, &mut next, &mut items, 0).ok_or(RedactError::TooDeep)?;
            Some(o)
        }
        Some(Object::Ref(r)) => {
            next.push(*r);
            None
        }
        _ => None,
    };
    let (objs, _) = outline_without_actions(doc, next, items).ok_or(RedactError::TooDeep)?;
    if let Some(o) = root {
        cat.set(b"Outlines".to_vec(), Object::Dict(o));
    }
    for (r, d) in objs {
        doc.set(r, Object::Dict(d));
    }
    Ok(())
}

/// A comment as the comments list sees it, less file attachments (removed with Attachments) and
/// redaction marks.
fn is_comment(subtype: &[u8]) -> bool {
    !matches!(subtype, b"FileAttachment" | b"Redact") && cleonpdf_annot::is_comment_subtype(&String::from_utf8_lossy(subtype))
}

/// The layers that are off in the default configuration.
fn hidden_layers(doc: &Document) -> Vec<ObjRef> {
    let Some((_, cat)) = catalog(doc) else { return Vec::new() };
    let Some(oc) = sub(doc, &cat, b"OCProperties") else { return Vec::new() };
    let Some(d) = sub(doc, &oc, b"D") else { return Vec::new() };
    let all: Vec<ObjRef> =
        oc.get(b"OCGs").and_then(|g| doc.resolve(g).as_array().map(|a| a.iter().filter_map(Object::as_ref).collect())).unwrap_or_default();
    let list = |k: &[u8]| -> Vec<ObjRef> {
        d.get(k).and_then(|g| doc.resolve(g).as_array().map(|a| a.iter().filter_map(Object::as_ref).collect())).unwrap_or_default()
    };
    let (on, off) = (list(b"ON"), list(b"OFF"));
    if d.name(b"BaseState") == Some(b"OFF") {
        all.into_iter().filter(|g| !on.contains(g)).collect()
    } else {
        off.into_iter().filter(|g| all.contains(g)).collect()
    }
}

/// Glyphs of hidden text, or content of hidden layers, on every page (`write` = remove them).
fn content_pass(doc: &mut Document, text: bool, layers: bool, write: bool) -> Result<usize, RedactError> {
    let off = if layers { hidden_layers(doc) } else { Vec::new() };
    if !text && off.is_empty() {
        return Ok(0);
    }
    let mut total = 0;
    // The original image and form XObjects the rewrite drops or replaces, on any page.
    let mut doomed = Vec::new();
    let n = cleonpdf_model::pages(doc).len();
    for pi in 0..n {
        let page = cleonpdf_model::pages(doc).swap_remove(pi);
        let Ok((list, data)) = page_streams(doc, &page.dict, pi) else {
            if write {
                return Err(RedactError::Unreadable(pi + 1));
            }
            continue;
        };
        let resources = page.dict.get(b"Resources").and_then(|r| doc.resolve(r).as_dict().cloned()).unwrap_or_default();
        let mut report = Report::default();
        let mode = if write { Mode::Apply } else { Mode::Verify };
        let mut scope = Scope::new(&[], mode, &mut report);
        if text {
            let c = page.crop(doc);
            scope.hidden_text = Some([c[0].min(c[2]), c[1].min(c[3]), c[0].max(c[2]), c[1].max(c[3])]);
        }
        scope.hidden_layers = off.clone();
        let out = process(doc, &mut scope, &data, &resources, Matrix::IDENTITY);
        // What the content draws past the saved-state limit can't be followed: removing hidden
        // content from it would be a guess, so the page is refused (PdfCraft #10335).
        if write && out.too_deep {
            return Err(RedactError::GraphicsStateTooDeep(pi + 1));
        }
        let blocks = scope.layer_blocks;
        total += out.residue + blocks + report.glyphs;
        if !write {
            continue;
        }
        doomed.extend_from_slice(&out.doomed);
        let mut new_list = list.clone();
        let mut changed = false;
        for (i, new) in out.streams.into_iter().enumerate() {
            let Some(bytes) = new else { continue };
            let mut dict = match &*doc.resolve(&list[i]) {
                Object::Stream(s) => s.dict.clone(),
                _ => Dict::new(),
            };
            dict.remove(b"Length");
            new_list[i] = Object::Ref(doc.add(Object::Stream(cleonpdf_cos::Stream::flate(dict, &bytes))));
            changed = true;
        }
        if changed || !out.xobjects.is_empty() || !out.replaced.is_empty() {
            let mut res = resources;
            if !out.xobjects.is_empty() || !out.replaced.is_empty() {
                let mut xo = res.get(b"XObject").and_then(|x| doc.resolve(x).as_dict().cloned()).unwrap_or_default();
                // A full save keeps whatever is still referenced: unlink the originals this page no
                // longer draws so the removed form or image bytes cannot survive in the saved file.
                let page_content: Vec<Vec<u8>> = new_list
                    .iter()
                    .map(|o| match &*doc.resolve(o) {
                        Object::Stream(s) => s.decoded().unwrap_or_default(),
                        _ => Vec::new(),
                    })
                    .collect();
                crate::interp::prune(&mut xo, &out.replaced, &page_content);
                for (n, r) in &out.xobjects {
                    xo.set(n.clone(), Object::Ref(*r));
                }
                res.set(b"XObject".to_vec(), Object::Dict(xo));
            }
            doc.update_dict(page.obj, |d| {
                d.set(b"Contents".to_vec(), Object::Array(new_list));
                d.set(b"Resources".to_vec(), Object::Dict(res));
            })?;
        }
    }
    // What a page no longer draws must not stay reachable through an inherited or shared
    // /Resources either.
    crate::interp::unlink_doomed(doc, &doomed)?;
    Ok(total)
}

/// How many items each category would remove (categories with nothing are included as 0).
pub fn scan(doc: &Document) -> Vec<(Hidden, usize)> {
    let cat = catalog(doc).map(|c| c.1).unwrap_or_default();
    let pages = cleonpdf_model::pages(doc);
    let annots: Vec<Dict> = pages.iter().flat_map(|p| annots_of(doc, &p.dict)).filter_map(|a| doc.resolve(&a).as_dict().cloned()).collect();
    let count_sub = |s: &[u8]| annots.iter().filter(|a| a.name(b"Subtype") == Some(s)).count();
    let names = sub(doc, &cat, b"Names").unwrap_or_default();
    let mut doc2 = doc.clone();
    HIDDEN
        .into_iter()
        .map(|h| {
            let n = match h {
                Hidden::Metadata => {
                    let info = doc.trailer().get(b"Info").and_then(|i| doc.resolve(i).as_dict().map(|d| d.len())).unwrap_or(0);
                    let xmp = usize::from(cat.contains(b"Metadata")) + pages.iter().filter(|p| p.dict.contains(b"Metadata")).count();
                    info + xmp
                }
                Hidden::Attachments => sub(doc, &names, b"EmbeddedFiles").map_or(0, |t| name_tree_len(doc, &t, 0)) + count_sub(b"FileAttachment"),
                Hidden::Comments => annots.iter().filter(|a| is_comment(a.name(b"Subtype").unwrap_or(b""))).count(),
                Hidden::FormFields => cleonpdf_forms::fields(doc).len(),
                Hidden::HiddenText => content_pass(&mut doc2, true, false, false).unwrap_or(0),
                Hidden::HiddenLayers => {
                    let off = hidden_layers(doc).len();
                    if off == 0 { 0 } else { off + content_pass(&mut doc2, false, true, false).unwrap_or(0) }
                }
                Hidden::Bookmarks => sub(doc, &cat, b"Outlines").map_or(0, |o| outline_len(doc, o.get(b"First"), 0)),
                Hidden::LinksActionsScripts => {
                    let listed = listed_annotations(doc);
                    count_sub(b"Link")
                        + usize::from(cat.get(b"OpenAction").is_some_and(|a| doc.resolve(a).as_dict().is_some()))
                        // additional actions wherever a full save keeps them: the catalog, pages,
                        // annotations, and fields no page lists (a nest too deep counts as one, as
                        // its removal is refused)
                        + owners(doc, &[b"AA"]).map_or(1, |(held, _)| held.iter().sum())
                        // a primary action that only action removal takes out (one with `/AA` is
                        // counted through it)
                        + annots.iter().filter(|a| primary_action_only(a)).count()
                        // fields no page lists (a listed widget is counted with the annotations above)
                        + field_dicts(doc)
                            .into_iter()
                            .filter(|(r, d)| r.is_none_or(|r| !listed.contains(&r)) && d.contains(b"A") && !d.contains(b"AA"))
                            .count()
                        // widgets and screens reached neither way (one with `/AA` is counted through it)
                        + unreached_actions(doc).map_or(0, |found| {
                            found.into_iter().filter(|r| doc.get(*r).as_dict().is_some_and(|d| !d.contains(b"AA"))).count()
                        })
                        + sub(doc, &names, b"JavaScript").map_or(0, |t| name_tree_len(doc, &t, 0))
                        + outline_action_count(doc, &cat)
                }
                Hidden::PrivateData => {
                    usize::from(cat.contains(b"PieceInfo"))
                        + pages.iter().filter(|p| p.dict.contains(b"PieceInfo")).count()
                        + page_thumbnails(doc).len()
                }
            };
            (h, n)
        })
        .collect()
}

/// The pages that hold a thumbnail (`/Thumb`), a picture of the page as it was whatever was removed
/// from it since (PdfCraft #6749). Only a page's own entry is one: elsewhere `/Thumb` can be a name
/// a producer chose (a collection item's field), so it is not swept from every dictionary.
///
/// The page tree's leaves come from the page walk, which also finds leaves without `/Type /Page`.
/// That walk stops at its limits and skips pages outside the tree, and a full save still keeps
/// such a page when something else names it (a destination), so every object of the file that
/// says it is a page is looked at as well, and so is every leaf of a page tree node (one with
/// `/Type /Pages`, or reached from the catalog's `/Pages`) that has no other `/Type`. A `/Kids`
/// array elsewhere (a form field's widgets) does not name pages.
fn page_thumbnails(doc: &Document) -> Vec<ObjRef> {
    let mut found: std::collections::BTreeSet<ObjRef> = cleonpdf_model::pages(doc)
        .into_iter()
        .filter(|p| p.dict.contains(b"Thumb") && matches!(p.dict.name(b"Type"), None | Some(b"Page")))
        .map(|p| p.obj)
        .collect();
    let mut nodes: Vec<ObjRef> =
        doc.root().and_then(|r| doc.get(r).as_dict().and_then(|d| d.get(b"Pages")).and_then(Object::as_ref)).into_iter().collect();
    for num in doc.object_numbers() {
        let r = ObjRef::new(num, doc.generation(num));
        let obj = doc.get(r);
        let Some(d) = obj.as_dict() else { continue };
        if d.name(b"Type") == Some(b"Page") && d.contains(b"Thumb") {
            found.insert(r);
        }
        if d.name(b"Type") == Some(b"Pages") {
            nodes.push(r);
        }
    }
    let mut seen = std::collections::HashSet::new();
    while let Some(node) = nodes.pop() {
        if !seen.insert(node) {
            continue;
        }
        let obj = doc.get(node);
        let Some(kids) = obj.as_dict().and_then(|d| d.get(b"Kids")) else { continue };
        let kids = doc.resolve(kids);
        for kid in kids.as_array().into_iter().flatten().filter_map(Object::as_ref) {
            let child = doc.get(kid);
            let Some(k) = child.as_dict() else { continue };
            if k.contains(b"Kids") {
                nodes.push(kid);
            } else if k.contains(b"Thumb") && matches!(k.name(b"Type"), None | Some(b"Page")) {
                found.insert(kid);
            }
        }
    }
    found.into_iter().collect()
}

/// The annotations the pages list by reference.
fn listed_annotations(doc: &Document) -> HashSet<ObjRef> {
    cleonpdf_model::pages(doc).iter().flat_map(|p| annots_of(doc, &p.dict)).filter_map(|a| a.as_ref()).collect()
}

/// Keys whose dictionary values map names a producer chooses to objects (resources, glyph
/// procedures, named destinations, role and class maps, private data by application). A name
/// there may be spelt like an owned entry (a font called `/AA`), so these maps are walked but
/// never stripped. Ported from PdfCraft's owner sweep.
const NAME_MAPS: [&[u8]; 14] = [
    b"Font",
    b"XObject",
    b"ExtGState",
    b"ColorSpace",
    b"Pattern",
    b"Shading",
    b"Properties",
    b"CharProcs",
    b"Dests",
    b"RoleMap",
    b"ClassMap",
    b"Colorants",
    b"Schema",
    b"PieceInfo",
];

/// How deep the owner sweep follows dictionaries and arrays written in place.
const MAX_DIRECT_DEPTH: usize = 64;

/// What a dictionary is to the owner sweep.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Held {
    /// An object that may own a swept entry.
    Owner,
    /// A [`NAME_MAPS`] map: its keys are names, its values owners.
    Map,
    /// An appearance dictionary (`/AP`): its dictionary values map appearance states.
    Appearances,
}

impl Held {
    fn child(self, key: &[u8]) -> Held {
        match self {
            Held::Owner if NAME_MAPS.contains(&key) => Held::Map,
            Held::Owner if key == b"AP" => Held::Appearances,
            Held::Appearances => Held::Map,
            _ => Held::Owner,
        }
    }
}

/// Indirect objects that hold a swept entry, each with the role it was reached in.
type Holders = Vec<(ObjRef, Held)>;

/// The objects reachable from the catalog (what a full save keeps) that hold one of `keys`
/// outside a name map, and how many dictionaries hold each key. Each object is read at most once
/// per [`Held`] role, so a shared or cyclic graph costs one step per object.
fn owners(doc: &Document, keys: &[&[u8]]) -> Result<(Vec<usize>, Holders), RedactError> {
    let mut held = vec![0usize; keys.len()];
    let mut holders = Vec::new();
    let Some(root) = doc.root() else { return Ok((held, holders)) };
    let mut next = vec![(root, Held::Owner)];
    let mut seen = HashSet::new();
    while let Some((r, role)) = next.pop() {
        if !seen.insert((r, role)) {
            continue;
        }
        if find_owned(&doc.get(r), role, keys, &mut held, &mut next, 0)? {
            holders.push((r, role));
        }
    }
    Ok((held, holders))
}

/// Counts the dictionaries in `o` (and what it holds in place) that hold one of `keys`, and
/// queues the indirect objects it names. Returns whether any key was found.
fn find_owned(o: &Object, role: Held, keys: &[&[u8]], held: &mut [usize], next: &mut Vec<(ObjRef, Held)>, depth: usize) -> Result<bool, RedactError> {
    if depth > MAX_DIRECT_DEPTH {
        return Err(RedactError::TooDeep);
    }
    let (d, role) = match o {
        Object::Ref(r) => {
            next.push((*r, role));
            return Ok(false);
        }
        Object::Array(a) => {
            let mut found = false;
            for v in a {
                found |= find_owned(v, Held::Owner, keys, held, next, depth + 1)?;
            }
            return Ok(found);
        }
        Object::Dict(d) => (d, role),
        // A stream's dictionary is never a name map.
        Object::Stream(s) => (&s.dict, Held::Owner),
        _ => return Ok(false),
    };
    let mut found = false;
    if role != Held::Map {
        for (i, k) in keys.iter().enumerate() {
            if d.contains(k)
                && let Some(n) = held.get_mut(i)
            {
                *n = n.saturating_add(1);
                found = true;
            }
        }
    }
    for (k, v) in d.iter() {
        found |= find_owned(v, role.child(k), keys, held, next, depth + 1)?;
    }
    Ok(found)
}

/// Removes `keys` from `o` and from what it holds in place, outside name maps. [`owners`] has
/// already refused anything nested past the depth limit.
fn strip_owned(o: &mut Object, role: Held, keys: &[&[u8]], depth: usize) {
    if depth > MAX_DIRECT_DEPTH {
        return;
    }
    let (d, role) = match o {
        Object::Array(a) => {
            for v in a {
                strip_owned(v, Held::Owner, keys, depth + 1);
            }
            return;
        }
        Object::Dict(d) => (d, role),
        Object::Stream(s) => (&mut s.dict, Held::Owner),
        _ => return,
    };
    if role != Held::Map {
        for k in keys {
            d.remove(k);
        }
    }
    let names: Vec<Vec<u8>> = d.iter().filter(|(_, v)| matches!(v, Object::Array(_) | Object::Dict(_))).map(|(k, _)| k.clone()).collect();
    for k in names {
        if let Some(v) = d.get_mut(&k) {
            strip_owned(v, role.child(&k), keys, depth + 1);
        }
    }
}

/// The form-field dictionaries under `/AcroForm /Fields` (through `/Kids`), each once. A field's
/// own `/A` acts when its widgets are used, so action removal must reach it as well as the
/// widgets the pages list. A field object, and an indirect `/Kids` array, is entered once however
/// many parents name it, so a cyclic or shared graph ends. The walk stops descending past
/// [`MAX_DIRECT_DEPTH`] (removal refuses such a nest).
fn field_dicts(doc: &Document) -> Vec<(Option<ObjRef>, Dict)> {
    let Some((_, cat)) = catalog(doc) else { return Vec::new() };
    let mut seen = HashSet::new();
    let mut entries = |o: Option<&Object>, depth: usize| -> Vec<(Option<ObjRef>, Dict, usize)> {
        let Some(o) = o else { return Vec::new() };
        if o.as_ref().is_some_and(|r| !seen.insert(r)) {
            return Vec::new();
        }
        doc.resolve(o)
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|e| Some((e.as_ref(), doc.resolve(&e).as_dict().cloned()?, depth)))
            .collect()
    };
    let mut todo = entries(sub(doc, &cat, b"AcroForm").as_ref().and_then(|af| af.get(b"Fields")), 0);
    let mut listed = HashSet::new();
    let mut fields = Vec::new();
    while let Some((r, d, depth)) = todo.pop() {
        if r.is_some_and(|r| !listed.insert(r)) {
            continue;
        }
        if depth < MAX_DIRECT_DEPTH {
            todo.extend(entries(d.get(b"Kids"), depth + 1));
        }
        fields.push((r, d));
    }
    fields
}

/// Widget and Screen annotations that hold an action (`/A`) and that a full save keeps, but that
/// neither a page's `/Annots` nor the field walk reaches: one only the structure tree names, or a
/// widget its parent's `/Kids` leaves out (PdfCraft #9438). The owner sweep follows every
/// reference from the catalog, so it finds them. Each is listed once, in object order.
fn unreached_actions(doc: &Document) -> Result<Vec<ObjRef>, RedactError> {
    let (_, holders) = owners(doc, &[b"A"])?;
    let listed = listed_annotations(doc);
    let fields: HashSet<ObjRef> = field_dicts(doc).into_iter().filter_map(|(r, _)| r).collect();
    let found: std::collections::BTreeSet<ObjRef> = holders
        .into_iter()
        .map(|(r, _)| r)
        .filter(|r| !listed.contains(r) && !fields.contains(r))
        .filter(|r| doc.get(*r).as_dict().is_some_and(|d| d.contains(b"A") && matches!(d.name(b"Subtype"), Some(b"Widget" | b"Screen"))))
        .collect();
    Ok(found.into_iter().collect())
}

/// Removes `/A` from every field dictionary, direct ones included: the spec lets a field be
/// written in place in `/Fields` or `/Kids`, and such a field has no object to update, so the
/// array that holds it is rewritten instead. Only what changed is written, and an object keeps its
/// kind. Bounded like the rest of the walk for a malformed nest.
fn strip_field_actions(doc: &mut Document, cat: &mut Dict) -> Result<(), RedactError> {
    let acro_ref = cat.get(b"AcroForm").and_then(Object::as_ref);
    let Some(mut acro) = cat.get(b"AcroForm").map(|o| (*doc.resolve(o)).clone()).filter(|o| o.as_dict().is_some()) else { return Ok(()) };
    let Some(fields_obj) = acro.as_dict().and_then(|d| d.get(b"Fields")).cloned() else { return Ok(()) };
    let fields_ref = fields_obj.as_ref();
    let mut seen = HashSet::new();
    seen.extend(fields_ref);
    let mut fields = (*doc.resolve(&fields_obj)).clone();
    if !strip_field_array(doc, &mut fields, 0, &mut seen)? {
        return Ok(());
    }
    match fields_ref {
        Some(r) => doc.set(r, fields),
        None => {
            if let Some(d) = acro.as_dict_mut() {
                d.set(b"Fields".to_vec(), fields);
            }
            match acro_ref {
                Some(r) => doc.set(r, acro),
                None => {
                    cat.set(b"AcroForm".to_vec(), acro);
                }
            }
        }
    }
    Ok(())
}

/// Strips `/A` from the fields listed in `array`, and from their `/Kids` below. Returns whether
/// `array` itself changed (a field written in place was rewritten); indirect fields and `/Kids`
/// arrays are written where they are, and only when something in them changed.
fn strip_field_array(doc: &mut Document, array: &mut Object, depth: usize, seen: &mut HashSet<ObjRef>) -> Result<bool, RedactError> {
    // Past the limit a deeper `/A` would stay in the file while the removal reported success.
    if depth > MAX_DIRECT_DEPTH {
        return Err(RedactError::FieldDepth);
    }
    let Object::Array(items) = array else { return Ok(false) };
    let mut changed = false;
    for item in items.iter_mut() {
        // A field, or a `/Kids` array, named more than once is stripped once: revisiting its
        // subtree for every occurrence is exponential in a small, crafted field graph.
        if let Some(r) = item.as_ref()
            && !seen.insert(r)
        {
            continue;
        }
        let mut field = (*doc.resolve(item)).clone();
        let Some(dict) = field.as_dict_mut() else { continue };
        let mut edited = dict.remove(b"A").is_some();
        if let Some(kids) = dict.get(b"Kids").cloned() {
            // A child list may be an indirect array: it is edited in place, or the actions in it
            // would stay in the file while the walk reported them removed.
            let kids_ref = kids.as_ref();
            if kids_ref.is_none_or(|r| seen.insert(r)) {
                let mut list = (*doc.resolve(&kids)).clone();
                if strip_field_array(doc, &mut list, depth + 1, seen)? {
                    match kids_ref {
                        Some(r) => doc.set(r, list),
                        None => {
                            dict.set(b"Kids".to_vec(), list);
                            edited = true;
                        }
                    }
                }
            }
        }
        if !edited {
            continue;
        }
        match item.as_ref() {
            Some(r) => doc.set(r, field),
            None => {
                *item = field;
                changed = true;
            }
        }
    }
    Ok(changed)
}

/// Whether an annotation's `/A` is an action (a Screen's as much as a widget's). A Movie
/// annotation's is not: it says whether and how its movie plays, and playing is the default
/// (ISO 32000, movie annotations), so taking out `/A false` would turn playback on (PdfCraft #9437).
fn has_primary_action(d: &Dict) -> bool {
    d.contains(b"A") && d.name(b"Subtype") != Some(b"Movie")
}

/// Whether an annotation holds a primary action (`/A`) that only action removal takes out: links
/// go whole, and one with `/AA` is counted through it.
fn primary_action_only(d: &Dict) -> bool {
    has_primary_action(d) && !d.contains(b"AA") && d.name(b"Subtype") != Some(b"Link")
}

/// Remove the chosen categories. Returns what was removed per category.
pub fn remove_hidden(doc: &mut Document, which: &[Hidden]) -> Result<Vec<(Hidden, usize)>, RedactError> {
    let counts = scan(doc);
    let count = |h: Hidden| counts.iter().find(|c| c.0 == h).map_or(0, |c| c.1);
    let (root, _) = catalog(doc).ok_or(RedactError::NothingToApply)?;
    let mut done = Vec::new();
    // Content first (it needs the layers and the form still in place).
    let (text, layers) = (which.contains(&Hidden::HiddenText), which.contains(&Hidden::HiddenLayers));
    if (text && count(Hidden::HiddenText) > 0) || (layers && count(Hidden::HiddenLayers) > 0) {
        content_pass(doc, text, layers, true)?;
    }
    if which.contains(&Hidden::FormFields) && count(Hidden::FormFields) > 0 {
        // Fields without appearances get one first, so their values stay visible.
        for f in cleonpdf_forms::fields(doc) {
            if f.widgets.iter().any(|w| !doc.get(w.obj).as_dict().is_some_and(|d| d.contains(b"AP"))) {
                cleonpdf_forms::redraw_field(doc, &f.name)?;
            }
        }
        let n = cleonpdf_model::pages(doc).len();
        cleonpdf_edit::flatten(doc, &(0..n).collect::<Vec<_>>(), false, true)?;
        doc.update_dict(root, |d| {
            d.remove(b"AcroForm");
        })?;
    }
    // Annotations: comments, attachments, links, actions.
    let drop_annot = |a: &Dict| -> bool {
        let s = a.name(b"Subtype").unwrap_or(b"");
        (which.contains(&Hidden::Comments) && is_comment(s))
            || (which.contains(&Hidden::Attachments) && s == b"FileAttachment")
            || (which.contains(&Hidden::LinksActionsScripts) && s == b"Link")
    };
    for p in cleonpdf_model::pages(doc) {
        let list = annots_of(doc, &p.dict);
        let mut removed: Vec<ObjRef> = Vec::new();
        for a in &list {
            if let Some(r) = a.as_ref()
                && doc.get(r).as_dict().is_some_and(drop_annot)
            {
                removed.push(r);
            }
        }
        let mut kept = Vec::new();
        for a in list {
            let Some(r) = a.as_ref() else {
                let mut a = a;
                // A direct annotation goes like an indirect one, and holds its own actions: they
                // are removed from the entry kept in the array.
                if let Object::Dict(d) = &a
                    && drop_annot(d)
                {
                    continue;
                }
                if which.contains(&Hidden::LinksActionsScripts)
                    && let Object::Dict(d) = &mut a
                {
                    if has_primary_action(d) {
                        d.remove(b"A");
                    }
                    d.remove(b"AA");
                }
                kept.push(a);
                continue;
            };
            let d = doc.get(r).as_dict().cloned().unwrap_or_default();
            let parent_gone = d.get(b"Parent").and_then(Object::as_ref).is_some_and(|x| removed.contains(&x));
            if removed.contains(&r) || (d.name(b"Subtype") == Some(b"Popup") && parent_gone) {
                continue;
            }
            if which.contains(&Hidden::LinksActionsScripts) && (d.contains(b"AA") || has_primary_action(&d)) {
                doc.update_dict(r, |d| {
                    if has_primary_action(d) {
                        d.remove(b"A");
                    }
                    d.remove(b"AA");
                })?;
            }
            kept.push(a);
        }
        let private = which.contains(&Hidden::PrivateData);
        let metadata = which.contains(&Hidden::Metadata);
        let actions = which.contains(&Hidden::LinksActionsScripts);
        doc.update_dict(p.obj, |d| {
            if kept.is_empty() {
                d.remove(b"Annots");
            } else {
                d.set(b"Annots".to_vec(), Object::Array(kept));
            }
            if private {
                d.remove(b"PieceInfo");
            }
            if metadata {
                d.remove(b"Metadata");
            }
            if actions {
                d.remove(b"AA");
            }
        })?;
    }
    let off = hidden_layers(doc);
    let mut cat = doc.get(root).as_dict().cloned().unwrap_or_default();
    let mut names = sub(doc, &cat, b"Names");
    for &h in which {
        match h {
            Hidden::Metadata => {
                cat.remove(b"Metadata");
                doc.trailer_mut().remove(b"Info");
            }
            Hidden::Attachments => {
                if let Some(n) = names.as_mut() {
                    n.remove(b"EmbeddedFiles");
                }
                cat.remove(b"AF");
            }
            Hidden::Bookmarks => {
                cat.remove(b"Outlines");
                if cat.name(b"PageMode") == Some(b"UseOutlines") {
                    cat.remove(b"PageMode");
                }
            }
            Hidden::LinksActionsScripts => {
                if cat.get(b"OpenAction").is_some_and(|a| doc.resolve(a).as_dict().is_some()) {
                    cat.remove(b"OpenAction");
                }
                cat.remove(b"AA");
                strip_field_actions(doc, &mut cat)?;
                if let Some(n) = names.as_mut() {
                    n.remove(b"JavaScript");
                }
                // Bookmarks that stay keep where they go, not what they run.
                if !which.contains(&Hidden::Bookmarks) {
                    strip_outline_actions(doc, &mut cat)?;
                }
            }
            Hidden::PrivateData => {
                cat.remove(b"PieceInfo");
                for page in page_thumbnails(doc) {
                    if page == root {
                        cat.remove(b"Thumb");
                        continue;
                    }
                    doc.update_dict(page, |d| {
                        d.remove(b"Thumb");
                    })?;
                }
            }
            Hidden::HiddenLayers if !off.is_empty() => {
                // The off layers leave the configuration (their content is gone already).
                if let Some(mut oc) = sub(doc, &cat, b"OCProperties") {
                    let keep = |o: &Object| !o.as_ref().is_some_and(|r| off.contains(&r));
                    if let Some(Object::Array(a)) = oc.get(b"OCGs").map(|g| (*doc.resolve(g)).clone()) {
                        oc.set(b"OCGs".to_vec(), Object::Array(a.into_iter().filter(keep).collect()));
                    }
                    if let Some(mut d) = sub(doc, &oc, b"D") {
                        for k in [&b"ON"[..], b"OFF", b"Order", b"Locked"] {
                            if let Some(Object::Array(a)) = d.get(k).map(|g| (*doc.resolve(g)).clone()) {
                                d.set(k.to_vec(), Object::Array(a.into_iter().filter(keep).collect()));
                            }
                        }
                        oc.set(b"D".to_vec(), Object::Dict(d));
                    }
                    cat.set(b"OCProperties".to_vec(), Object::Dict(oc));
                }
            }
            _ => {}
        }
        let n = count(h);
        if n > 0 {
            done.push((h, n));
        }
    }
    if let Some(n) = names {
        cat.set(b"Names".to_vec(), Object::Dict(n));
    }
    doc.set(root, Object::Dict(cat));
    // Additional actions on every object a full save keeps that still holds them: fields no page
    // lists (their keystroke, format, validate and calculate scripts), widgets only a field names,
    // and anything else (ported from PdfCraft's owner sweep). It reads the catalog as written above.
    if which.contains(&Hidden::LinksActionsScripts) {
        // Widgets and screens that hold an action but that neither a page nor the field walk
        // reaches (PdfCraft #9438). The sweep follows the catalog as written above, so the open
        // action and scripts removed there no longer count, and a chain of them nested past a
        // walk's depth can't stop it.
        for r in unreached_actions(doc)? {
            doc.update_dict(r, |d| {
                d.remove(b"A");
            })?;
        }
        let keys: [&[u8]; 1] = [b"AA"];
        for (r, role) in owners(doc, &keys)?.1 {
            let mut o = (*doc.get(r)).clone();
            strip_owned(&mut o, role, &keys, 0);
            doc.set(r, o);
        }
    }
    if done.is_empty() {
        return Err(RedactError::NothingToApply);
    }
    doc.require_full_save();
    Ok(done)
}

/// Sanitize Document: remove every category of hidden information.
pub fn sanitize(doc: &mut Document) -> Result<Vec<(Hidden, usize)>, RedactError> {
    match remove_hidden(doc, &HIDDEN) {
        // Nothing hidden is fine for Sanitize: the full rewrite still drops old revisions.
        Err(RedactError::NothingToApply) => {
            doc.require_full_save();
            Ok(Vec::new())
        }
        r => r,
    }
}
