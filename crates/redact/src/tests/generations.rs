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

/// A form the page draws outside the mark lists the redacted image in its own resources without
/// drawing it (a resource dictionary a producer shares): the form loses the entry, under the
/// generation the page used or another, so the image leaves the file.
#[test]
fn a_redacted_image_listed_by_a_form_drawn_outside_the_mark_leaves_the_file() {
    for listed in [0, 1] {
        let mut doc = image_named_by_two_generations(0, None, Some(listed));
        mark(&mut doc, 0, &[[0.0, 0.0, 120.0, 120.0]], "");
        assert_eq!(apply(&mut doc, None).unwrap().images_removed, 1);
        assert!(content(&doc, 0).contains("/Fm Do"), "the form outside the mark is still drawn");
        assert!(!saved_holds(&doc, b"TWOGENERATIONS!"), "the form lists 7 {listed} R: the image is still reachable");
    }
}

/// A form that still draws the image (outside the mark) keeps it: only a name no content draws
/// is unlinked.
#[test]
fn a_form_that_draws_the_redacted_image_elsewhere_keeps_it() {
    let image = "/Type /XObject /Subtype /Image /Width 15 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8";
    let mut doc = pdf(vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /Resources << /XObject << /Im 7 0 R /Fm 8 0 R >> >> >>".to_vec(),
        stream("", b"q 100 0 0 100 0 0 cm /Im Do Q q 1 0 0 1 200 200 cm /Fm Do Q"),
        FONT.replace("95 0 R", "6 0 R").into_bytes(),
        widths(),
        stream(image, b"TWOGENERATIONS!"),
        stream("/Type /XObject /Subtype /Form /BBox [0 0 50 50] /Resources << /XObject << /Im 7 0 R >> >>", b"q 50 0 0 50 0 0 cm /Im Do Q"),
    ]);
    mark(&mut doc, 0, &[[0.0, 0.0, 120.0, 120.0]], "");
    assert_eq!(apply(&mut doc, None).unwrap().images_removed, 1);
    let form = doc.get(ObjRef::new(8, 0)).as_dict().cloned().unwrap();
    let res = doc.resolve(form.get(b"Resources").unwrap()).as_dict().cloned().unwrap();
    let xo = doc.resolve(res.get(b"XObject").unwrap()).as_dict().cloned().unwrap();
    assert_eq!(xo.get(b"Im"), Some(&Object::Ref(ObjRef::new(7, 0))), "the form still draws the image");
}
