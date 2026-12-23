//! A font without shapes, for text that is only there to be found, selected and copied: the text
//! layer over a scan (rendering mode 3).
//!
//! Standard Helvetica holds only Western European characters, and embedding a real font for the
//! rest would add megabytes nobody sees. This one is written here, a TrueType program of blank
//! glyphs in a few widths, so it takes about a kilobyte and needs no font file; `/ToUnicode` says
//! which character each code stands for.

use std::fmt::Write as _;

use cleonpdf_cos::{Dict, Document, Object, PdfString, Stream};

/// Marks the font's dictionary: it can be searched and copied, but not drawn with.
pub(crate) const MARK: &[u8] = b"PCInvisible";
/// Its `/BaseFont`.
const NAME: &str = "CleonPDFInvisible";
/// The glyphs' widths are multiples of this, in thousandths of an em…
const WIDTH_STEP: u16 = 50;
/// …up to one em.
const WIDTHS: u16 = 20;
/// The most characters one font can hold.
pub const MAX_CHARS: usize = 65_000;

/// The glyph for `c`: number *n* is *n* × [`WIDTH_STEP`] wide, about as wide as the character is.
fn glyph(c: char) -> u16 {
    let base = crate::accents::decompose_accent(c).first().map_or(c, |(_, base)| *base);
    let mut buf = [0u8; 4];
    let width = match crate::win_ansi_byte(base) {
        Some(_) => crate::helvetica_width(base.encode_utf8(&mut buf), 1000.0),
        // Hangul syllables are set in a square too, though lines don't break between them.
        None if crate::kinsoku::wide(c) || ('\u{AC00}'..='\u{D7A3}').contains(&c) => crate::cjk_width(c.encode_utf8(&mut buf), 1000.0).max(500.0),
        None if c.is_uppercase() => 700.0,
        None => 550.0,
    };
    ((width / f64::from(WIDTH_STEP)).round().clamp(1.0, f64::from(WIDTHS))) as u16
}

/// The advance of `text` at size 1.
pub fn width(text: &str) -> f64 {
    text.chars().map(|c| f64::from(glyph(c) * WIDTH_STEP) / 1000.0).sum()
}

/// The code of the character at `index` in the font's list.
pub fn code(index: usize) -> Option<u16> {
    u16::try_from(index.checked_add(1)?).ok()
}

/// Add the font to `doc`, holding `chars` in this order ([`code`]), and return its reference.
pub fn add(doc: &mut Document, chars: &[char]) -> Result<Object, String> {
    if chars.is_empty() || chars.len() > MAX_CHARS {
        return Err(format!("an invisible font holds 1 to {MAX_CHARS} characters"));
    }
    let mut stream = |mut dict: Dict, bytes: Vec<u8>, length1: bool| {
        if length1 {
            dict.set(b"Length1".to_vec(), Object::Int(bytes.len() as i64));
        }
        Object::Ref(doc.add(Object::Stream(Stream::flate(dict, &bytes))))
    };
    let program = stream(Dict::new(), program(), true);
    let gids = [0u16].into_iter().chain(chars.iter().map(|c| glyph(*c))).flat_map(u16::to_be_bytes).collect();
    let gids = stream(Dict::new(), gids, false);
    let unicode = stream(Dict::new(), to_unicode(chars).into_bytes(), false);

    let mut descriptor = Dict::new();
    descriptor.set(b"Type".to_vec(), Object::name("FontDescriptor"));
    descriptor.set(b"FontName".to_vec(), Object::name(NAME));
    descriptor.set(b"Flags".to_vec(), Object::Int(4));
    descriptor.set(b"FontBBox".to_vec(), Object::Array([0, -210, 1000, 720].map(Object::Int).to_vec()));
    descriptor.set(b"ItalicAngle".to_vec(), Object::Int(0));
    descriptor.set(b"Ascent".to_vec(), Object::Int(720));
    descriptor.set(b"Descent".to_vec(), Object::Int(-210));
    descriptor.set(b"CapHeight".to_vec(), Object::Int(720));
    descriptor.set(b"StemV".to_vec(), Object::Int(80));
    descriptor.set(b"FontFile2".to_vec(), program);
    let descriptor = Object::Ref(doc.add(Object::Dict(descriptor)));

    let mut system = Dict::new();
    system.set(b"Registry".to_vec(), Object::String(PdfString::literal(b"Adobe".to_vec())));
    system.set(b"Ordering".to_vec(), Object::String(PdfString::literal(b"Identity".to_vec())));
    system.set(b"Supplement".to_vec(), Object::Int(0));
    let mut cid = Dict::new();
    cid.set(b"Type".to_vec(), Object::name("Font"));
    cid.set(b"Subtype".to_vec(), Object::name("CIDFontType2"));
    cid.set(b"BaseFont".to_vec(), Object::name(NAME));
    cid.set(b"CIDSystemInfo".to_vec(), Object::Dict(system));
    cid.set(b"FontDescriptor".to_vec(), descriptor);
    cid.set(b"CIDToGIDMap".to_vec(), gids);
    let widths = chars.iter().map(|c| Object::Int(i64::from(glyph(*c) * WIDTH_STEP))).collect();
    cid.set(b"W".to_vec(), Object::Array(vec![Object::Int(1), Object::Array(widths)]));
    let cid = Object::Ref(doc.add(Object::Dict(cid)));

    let mut font = Dict::new();
    font.set(b"Type".to_vec(), Object::name("Font"));
    font.set(b"Subtype".to_vec(), Object::name("Type0"));
    font.set(b"BaseFont".to_vec(), Object::name(NAME));
    font.set(b"Encoding".to_vec(), Object::name("Identity-H"));
    font.set(b"DescendantFonts".to_vec(), Object::Array(vec![cid]));
    font.set(b"ToUnicode".to_vec(), unicode);
    font.set(MARK.to_vec(), Object::Bool(true));
    Ok(Object::Ref(doc.add(Object::Dict(font))))
}

fn to_unicode(chars: &[char]) -> String {
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for (block, part) in chars.chunks(100).enumerate() {
        let _ = writeln!(s, "{} beginbfchar", part.len());
        for (i, c) in part.iter().enumerate() {
            let Some(code) = code(block * 100 + i) else { continue };
            let _ = write!(s, "<{code:04X}> <");
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(s, "{unit:04X}");
            }
            s.push_str(">\n");
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s
}

/// The TrueType program: blank glyphs, number *n* being *n* × [`WIDTH_STEP`] wide (OpenType
/// specification; the tables a PDF needs, ISO 32000-2 §9.9.1).
fn program() -> Vec<u8> {
    let glyphs = WIDTHS + 1;
    let words = |w: &[u16]| w.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
    let below: u16 = (-210i16).cast_unsigned();
    // Version 1.0, revision 1.0, checksum (filled in below), magic, flags, 1000 units per em,
    // two dates, the bounds, style, smallest size, direction, short offsets, glyph format.
    let head = words(&[1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, below, 1000, 720, 0, 8, 2, 0, 0]);
    let hhea = words(&[1, 0, 720, below, 0, WIDTHS * WIDTH_STEP, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, glyphs]);
    let maxp = words(&[1, 0, glyphs, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0]);
    let hmtx = words(&(0..glyphs).flat_map(|n| [n * WIDTH_STEP, 0]).collect::<Vec<_>>());
    let loca = vec![0u8; (usize::from(glyphs) + 1) * 2];
    // No glyph has an outline; a table of no bytes at all trips some readers.
    let glyf = vec![0u8; 4];
    let tables: [(&[u8; 4], Vec<u8>); 6] = [(b"glyf", glyf), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp)];
    let sum = |bytes: &[u8]| {
        bytes.chunks(4).fold(0u32, |s, c| {
            let mut word = [0u8; 4];
            word.iter_mut().zip(c).for_each(|(w, b)| *w = *b);
            s.wrapping_add(u32::from_be_bytes(word))
        })
    };
    // Six tables: the search fields are 64, 2 and 32.
    let mut out = words(&[1, 0, 6, 64, 2, 32]);
    let mut at = 12 + 16 * tables.len();
    let mut head_at = 0;
    for (tag, data) in &tables {
        if *tag == b"head" {
            head_at = at;
        }
        out.extend_from_slice(*tag);
        for v in [sum(data), at as u32, data.len() as u32] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let adjust = 0xB1B0_AFBAu32.wrapping_sub(sum(&out)).to_be_bytes();
    if let Some(slot) = out.get_mut(head_at + 8..head_at + 12) {
        slot.copy_from_slice(&adjust);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::Metrics;
    use skrifa::{
        FontRef, MetadataProvider,
        instance::{LocationRef, Size},
        raw::TableProvider,
    };

    #[test]
    fn the_program_is_a_font_of_blank_glyphs() {
        let bytes = program();
        let font = FontRef::new(&bytes).unwrap();
        assert_eq!(font.maxp().unwrap().num_glyphs(), 21);
        assert_eq!(font.head().unwrap().units_per_em(), 1000);
        let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
        for n in 0..21u32 {
            assert_eq!(metrics.advance_width(n.into()), Some(n as f32 * 50.0));
        }
        // The whole file sums to the constant the specification asks for.
        let total = bytes.chunks(4).fold(0u32, |s, c| s.wrapping_add(u32::from_be_bytes(c.try_into().unwrap())));
        assert_eq!(total, 0xB1B0_AFBA);
    }

    #[test]
    fn its_text_reads_back_in_any_script_but_it_draws_none() {
        let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [] /Count 0 >>\nendobj\ntrailer\n<< /Size 3 /Root 1 0 R >>\n%%EOF\n";
        let mut doc = Document::open(std::sync::Arc::new(pdf.to_vec())).unwrap();
        let chars: Vec<char> = "Łódź Щє猫がç한😀".chars().collect();
        let font = add(&mut doc, &chars).unwrap();
        let dict = doc.resolve(&font).as_dict().cloned().unwrap();
        let m = Metrics::from_dict(&doc, &dict);
        let bytes: Vec<u8> = (0..chars.len()).flat_map(|i| code(i).unwrap().to_be_bytes()).collect();
        assert_eq!(m.decode(&bytes), chars.iter().collect::<String>());
        let advance: f64 = m.codes(&bytes).iter().map(|(c, _)| m.width(*c)).sum();
        assert!((advance - width(&chars.iter().collect::<String>())).abs() < 1e-9, "{advance}");
        // Text rewritten in it would vanish from the page, so it offers no codes for new text.
        assert_eq!(m.encode("Ł"), None);
        assert_eq!(width("猫"), 1.0);
        assert!(width("i") < width("m") && width("ł") > 0.0);
        assert!(add(&mut doc, &[]).is_err());
    }
}
