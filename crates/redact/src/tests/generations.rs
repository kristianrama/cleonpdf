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

/// The structure tree names the redacted page, or the form rewritten from it, under another
/// generation: cos reads the same object, so the element still loses its description and its
/// MCR is pointed at the copy, and the secret leaves the file (PdfCraft #10168).
#[test]
fn structure_elements_naming_the_page_or_form_under_another_generation_are_cleaned() {
    let content = b"/P <</MCID 0>> BDC BT /F1 10 Tf 10 200 Td (SECRET) Tj ET EMC /P <</MCID 1>> BDC BT /F1 10 Tf 10 100 Td (Public) Tj ET EMC";
    let mut doc = pdf(vec![
        b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 7 0 R /MarkInfo << /Marked true >> >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /StructParents 0 /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
        stream("", content),
        FONT.replace("95 0 R", "6 0 R").into_bytes(),
        widths(),
        b"<< /Type /StructTreeRoot /K 8 0 R >>".to_vec(),
        b"<< /S /Document /P 7 0 R /K [9 0 R 10 0 R] >>".to_vec(),
        b"<< /S /P /P 8 0 R /Pg 3 1 R /ActualText (LEAK_PAGE_TAG) /K 0 >>".to_vec(),
        b"<< /S /P /P 8 0 R /Pg 3 1 R /ActualText (Public) /K 1 >>".to_vec(),
    ]);
    mark(&mut doc, 0, &[[5.0, 195.0, 60.0, 212.0]], "");
    assert_eq!(apply(&mut doc, None).unwrap().tags, 1);
    let secret = doc.get(ObjRef::new(9, 0)).as_dict().cloned().unwrap();
    assert!(!secret.contains(b"ActualText"), "the element naming 3 1 R kept its description");
    assert!(doc.get(ObjRef::new(10, 0)).as_dict().unwrap().contains(b"ActualText"), "untouched content keeps its tags");

    let mut doc = one_page(
        b"/Fm Do",
        "/XObject << /Fm 7 0 R >>",
        vec![
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 300 300] /Resources << /Font << /F1 5 0 R >> >>",
                b"/P <</MCID 0>> BDC BT /F1 10 Tf 10 200 Td (SECRET) Tj ET EMC /P <</MCID 1>> BDC BT /F1 10 Tf 10 100 Td (Public) Tj ET EMC",
            ),
            b"<< /Type /StructTreeRoot /K 9 0 R >>".to_vec(),
            b"<< /S /Document /P 8 0 R /K [10 0 R 11 0 R] >>".to_vec(),
            b"<< /S /P /P 9 0 R /Pg 3 0 R /ActualText (LEAK_FORM_TAG) /K 12 0 R >>".to_vec(),
            b"<< /S /P /P 9 0 R /Pg 3 0 R /ActualText (Public) /K 13 0 R >>".to_vec(),
            b"<< /Type /MCR /Pg 3 0 R /Stm 7 1 R /MCID 0 >>".to_vec(),
            b"<< /Type /MCR /Pg 3 0 R /Stm 7 1 R /StmOwn 7 1 R /MCID 1 >>".to_vec(),
        ],
    );
    doc.update_dict(doc.root().unwrap(), |d| d.set(b"StructTreeRoot".to_vec(), Object::Ref(ObjRef::new(8, 0)))).unwrap();
    mark(&mut doc, 0, &[[5.0, 195.0, 60.0, 212.0]], "");
    apply(&mut doc, None).unwrap();
    assert!(!saved_holds(&doc, b"LEAK_FORM_TAG"), "the element whose MCR names 7 1 R kept its description");
    assert!(!saved_holds(&doc, b"SECRET"), "an MCR naming 7 1 R kept the original form reachable");
    let mcr = doc.get(ObjRef::new(13, 0)).as_dict().cloned().unwrap();
    let copy = mcr.get(b"Stm").and_then(Object::as_ref).unwrap();
    assert_ne!(copy.num, 7, "the surviving MCR points at the rewritten form");
    assert_eq!(mcr.get(b"StmOwn").and_then(Object::as_ref), Some(copy));
}
