use superdocuments::pdf::{
    page_profile::{inspect_page_ocr_source, WholePageOcrCapability},
    parser::{Document, NativePagePaintError},
};
fn pdf(content: &str) -> Vec<u8> {
    let objs=["<< /Type /Catalog /Pages 2 0 R >>".to_owned(),"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /XObject << /Logo 6 0 R /F 7 0 R >> >> >>".to_owned(),format!("<< /Length {} >>\nstream\n{content}\nendstream",content.len()),"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >>\nstream\nx\nendstream".to_owned(),"<< /Type /XObject /Subtype /Form /BBox [0 0 20 20] /Length 0 >>\nstream\n\nendstream".to_owned()];
    let mut b = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(b.len());
        b.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = b.len();
    b.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets {
        b.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    b.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    b
}
#[test]
fn outline_paint_and_small_logo_are_not_full_page_ocr_input() {
    // Two visibly filled vector outlines, a small image and one native stamp. No inference that
    // the vector shapes are letters: whole-page compositing is required regardless of semantics.
    let b=pdf("10 50 m 30 100 l 50 50 l 40 50 l 36 65 l 24 65 l 20 50 l h f 60 50 m 60 100 90 100 90 50 c h f q 10 0 0 10 8 8 cm /Logo Do Q BT /F1 12 Tf 10 10 Td (stamp) Tj ET");
    let d = Document::parse(&b).unwrap();
    let old = d.markdown();
    let e = inspect_page_ocr_source(&b, 1, 4096, 4096).unwrap();
    assert_eq!(e.verdict.text_chars, 5);
    assert_eq!(e.verdict.reason, None);
    assert_eq!(e.paint.vector_paint_ops, 2);
    assert_eq!(e.paint.curve_ops, 1);
    assert_eq!(e.paint.text_show_ops, 1);
    assert_eq!(e.paint.direct_image_ops, 1);
    assert_eq!(
        e.whole_page_ocr,
        WholePageOcrCapability::WholePageCompositorRequired
    );
    assert_eq!(d.markdown(), old);
}
#[test]
fn one_image_is_unverified_not_a_full_page_receipt() {
    let b = pdf("q 200 0 0 200 0 0 cm /Logo Do Q");
    let e = inspect_page_ocr_source(&b, 1, 4096, 4096).unwrap();
    assert_eq!(e.paint.direct_image_ops, 1);
    assert_eq!(
        e.whole_page_ocr,
        WholePageOcrCapability::UnverifiedSingleImage
    );
    let clipped = pdf("0 0 20 20 re W n /Logo Do");
    let e = inspect_page_ocr_source(&clipped, 1, 4096, 4096).unwrap();
    assert_eq!(e.paint.clip_ops, 1);
    assert_eq!(
        e.whole_page_ocr,
        WholePageOcrCapability::WholePageCompositorRequired
    );
}
#[test]
fn forms_and_inline_image_refuse_full_page_equivalence() {
    let b = pdf("/F Do /Logo Do");
    let e = inspect_page_ocr_source(&b, 1, 4096, 4096).unwrap();
    assert_eq!(e.paint.unresolved_xobject_ops, 1);
    assert_eq!(
        e.whole_page_ocr,
        WholePageOcrCapability::WholePageCompositorRequired
    );
    let b = pdf("BI /W 1 /H 1 /BPC 8 /CS /G ID x EI /Logo Do");
    let d = Document::parse(&b).unwrap();
    let paint = d.native_page_paint_evidence(1, 4096, 4096).unwrap();
    assert!(paint.inline_image_encountered);
    assert!(!paint.scan_complete);
    assert_eq!(paint.direct_image_ops, 0);
}
#[test]
fn no_observed_paint_and_limits_are_explicit() {
    let b = pdf("q Q");
    let e = inspect_page_ocr_source(&b, 1, 4096, 4096).unwrap();
    assert_eq!(e.whole_page_ocr, WholePageOcrCapability::NoPaintObserved);
    let d = Document::parse(&b).unwrap();
    assert_eq!(
        d.native_page_paint_evidence(0, 4096, 4096),
        Err(NativePagePaintError::Page)
    );
    assert_eq!(
        d.native_page_paint_evidence(1, 4096, 1),
        Err(NativePagePaintError::Budget)
    );
    assert!(d.native_page_paint_evidence(1, 1, 4096).is_err());
}
