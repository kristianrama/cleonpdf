//! Objects named under another generation. CleonPDF's cos reads an object by its number alone, so
//! `7 1 R` reads object 7 whatever generation the file gives it, and so does a full save: a
//! removal that matches a reference exactly misses the other spellings (PdfCraft #10123).

use super::*;

/// One page draws the image object 7 under the mark as `7 {drawn} R`. A /Pages node with no pages
/// lists it in its own resources as `7 {node} R`, and a form the page draws outside the mark as
/// `7 {form} R`, each where given.
fn image_named_by_two_generations(drawn: u16, node: Option<u16>, form: Option<u16>) -> Document {
    let im = |g: Option<u16>| g.map(|g| format!("/Im 7 {g} R")).unwrap_or_default();
    let image = "/Type /XObject /Subtype /Image /Width 15 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8";
    pdf(vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 8 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /Resources << /XObject << /Im 7 {drawn} R /Fm 9 0 R >> >> >>")
            .into_bytes(),
        stream("", b"q 100 0 0 100 0 0 cm /Im Do Q q 1 0 0 1 200 200 cm /Fm Do Q"),
        FONT.replace("95 0 R", "6 0 R").into_bytes(),
        widths(),
        stream(image, b"TWOGENERATIONS!"),
        format!("<< /Type /Pages /Parent 2 0 R /Kids [] /Count 0 /Resources << /XObject << {} >> >> >>", im(node)).into_bytes(),
        stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << {} >> >>", im(form)), b"0 0 5 5 re f"),
    ])
}

/// The page draws the image under one generation, and a /Pages node with no pages lists it under
/// another, which cos reads as the same object: the node loses it, so the image leaves the file.
#[test]
fn a_redacted_image_listed_under_another_generation_leaves_the_file() {
    for (drawn, listed) in [(0, 1), (1, 0), (0, 7)] {
        let mut doc = image_named_by_two_generations(drawn, Some(listed), None);
        mark(&mut doc, 0, &[[0.0, 0.0, 120.0, 120.0]], "");
        assert_eq!(apply(&mut doc, None).unwrap().images_removed, 1, "drawn as 7 {drawn} R");
        assert!(!saved_holds(&doc, b"TWOGENERATIONS!"), "drawn as 7 {drawn} R, the node lists 7 {listed} R: the image is still reachable");
    }
}
