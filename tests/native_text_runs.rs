use superdocuments::pdf::parser::{Document, NativeTextRunError};

fn pdf(content: &str) -> Vec<u8> {
    let cmap = "begincmap 3 beginbfchar <41> <0041> <31> <0031> <42> <0042> endbfchar endcmap";
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{}\nendstream",content.len(),content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{}\nendstream",cmap.len(),cmap),
    ];
    let mut b = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(b.len());
        b.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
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
fn rise_and_size_before_line_fold() {
    let raw=pdf("BT /F1 12 Tf 1 0 0 1 20 100 Tm (A) Tj /F1 7 Tf 1 0 0 1 29 100 Tm 4 Ts (1) Tj -3 Ts 1 0 0 1 34 100 Tm (1) Tj /F1 12 Tf 0 Ts 1 0 0 1 39 100 Tm (B) Tj ET");
    let doc = Document::parse(&raw).unwrap();
    let old = doc.page_boxes();
    let md = doc.markdown();
    let runs = doc.native_text_runs(1, 100, 100).unwrap();
    assert_eq!(
        runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        ["A", "1", "1", "B"]
    );
    for (i, (baseline, size, rise, x)) in [
        (100., 12., 0., 20.),
        (104., 7., 4., 29.),
        (97., 7., -3., 34.),
        (100., 12., 0., 39.),
    ]
    .into_iter()
    .enumerate()
    {
        let r = &runs[i];
        let p = r.placement.unwrap();
        assert_eq!(r.ordinal, i);
        assert!(r.mapped);
        assert_eq!(
            (p.baseline_y, p.font_size, p.text_rise, p.x),
            (baseline, size, rise, x)
        );
        assert!(p.explicit_x);
    }
    assert_eq!(doc.page_boxes(), old);
    assert_eq!(doc.markdown(), md);
    assert_eq!(
        old[0].iter().map(|r| r.3).collect::<Vec<_>>(),
        vec![100.; 4]
    );
}
#[test]
fn axis_scale_translation_and_skew_refusal() {
    let raw = pdf(
        "q 2 0 0 3 10 20 cm BT /F1 8 Tf 2 0 0 2 5 10 Tm 2 Ts (A) Tj 1 1 0 1 7 11 Tm (B) Tj ET Q",
    );
    let d = Document::parse(&raw).unwrap();
    let r = d.native_text_runs(1, 10, 10).unwrap();
    let p = r[0].placement.unwrap();
    assert_eq!((p.x, p.baseline_y, p.vertical_em), (20., 62., 48.));
    assert!(r[1].placement.is_none());
}
#[test]
fn rise_persists_across_bt_and_restores_q() {
    let raw=pdf("BT /F1 10 Tf 2 Ts 1 0 0 1 10 20 Tm (A) Tj ET q BT 4 Ts 1 0 0 1 15 20 Tm (1) Tj ET Q BT 1 0 0 1 20 20 Tm (B) Tj ET");
    let d = Document::parse(&raw).unwrap();
    let r = d.native_text_runs(1, 10, 10).unwrap();
    assert_eq!(
        r.iter()
            .map(|x| x.placement.unwrap().baseline_y)
            .collect::<Vec<_>>(),
        [22., 24., 22.]
    );
}
#[test]
fn no_inferred_x_or_ink_box_from_unknown_advance() {
    let raw = pdf("BT /F1 12 Tf 1 0 0 1 10 20 Tm [(A) -220 (B)] TJ (1) Tj ET");
    let d = Document::parse(&raw).unwrap();
    let r = d.native_text_runs(1, 10, 10).unwrap();
    assert_eq!(
        r.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
        ["A", "B", "1"]
    );
    assert!(r[0].placement.unwrap().explicit_x);
    assert!(!r[1].placement.unwrap().explicit_x);
    assert!(!r[2].placement.unwrap().explicit_x);
}
#[test]
fn capture_budgets_and_invalid_page_refuse() {
    let raw = pdf("BT /F1 10 Tf (A) Tj (B) Tj ET");
    let d = Document::parse(&raw).unwrap();
    assert_eq!(
        d.native_text_runs(1, 1, 10),
        Err(NativeTextRunError::Budget)
    );
    assert_eq!(
        d.native_text_runs(1, 10, 1),
        Err(NativeTextRunError::Budget)
    );
    assert_eq!(d.native_text_runs(0, 10, 10), Err(NativeTextRunError::Page));
    assert_eq!(
        d.native_text_runs(1, 100001, 10),
        Err(NativeTextRunError::Budget)
    );
}

#[test]
fn graph_envelope_retains_source_identity_and_unlocated_runs() {
    use superdocuments::graph::{from_native_markdown, from_native_pdf_page_evidence};
    let content="BT /F1 12 Tf 1 0 0 1 20 100 Tm (A) Tj /F1 7 Tf 1 0 0 1 29 100 Tm 4 Ts (1) Tj 1 1 0 1 34 100 Tm (B) Tj ET";
    let raw = pdf(content);
    let e = from_native_pdf_page_evidence(&raw, 1, 100, 1000).unwrap();
    assert_eq!(e.source_sha256(), apeiron::crypto::sha256::sha256(&raw));
    assert_eq!(e.page(), 1);
    let doc = Document::parse(&raw).unwrap();
    let paint = doc
        .native_page_paint_evidence(1, 16 * 1024 * 1024, 4_000_000)
        .unwrap();
    assert_eq!(e.paint_evidence(), &paint);
    assert_eq!(paint.text_show_ops, 3);
    let mut before = from_native_markdown(
        &format!("<!-- page 1 -->\n{}", doc.markdown_pages()[0]),
        concat!("superdocuments-", env!("CARGO_PKG_VERSION")),
    );
    before.pages[0].width_pts = 0.;
    before.pages[0].height_pts = 0.;
    assert_eq!(&before, e.graph());
    let j: serde_json::Value = serde_json::from_str(&e.to_json()).unwrap();
    assert_eq!(j["source_page"], 1);
    assert_eq!(j["native_text_only"], true);
    assert_eq!(j["paint"]["text_show_ops"], 3);
    assert_eq!(j["paint"]["scan_complete"], true);
    assert_eq!(j["source_runs"][1]["text"], "1");
    assert_eq!(j["source_runs"][1]["placement"]["baseline_y"], 104.);
    assert!(j["source_runs"][1]["ink_bbox"].is_null());
    assert!(j["source_runs"][1]["graph_span_ref"].is_null());
    assert!(j["source_runs"][2]["placement"].is_null());
    assert!(e.graph().pages[0]
        .regions
        .iter()
        .all(|r| r.bbox.is_none() && r.spans.iter().all(|s| s.bbox.is_none())));
    let other = pdf(&format!("{content}\n% different source bytes"));
    let f = from_native_pdf_page_evidence(&other, 1, 100, 1000).unwrap();
    assert_ne!(e.source_sha256(), f.source_sha256());
    assert_eq!(e.source_runs(), f.source_runs());
    assert_eq!(e.graph(), f.graph());
}
#[test]
fn native_graph_envelope_refuses_unavailable_page_or_source_budget() {
    use superdocuments::graph::{
        from_native_pdf_page_evidence as build, NativePdfPageEvidenceError as E,
    };
    let raw = pdf("BT /F1 10 Tf (A) Tj (B) Tj ET");
    assert_eq!(
        build(&raw, 2, 10, 100),
        Err(E::Runs(NativeTextRunError::Page))
    );
    assert_eq!(
        build(&raw, 1, 1, 100),
        Err(E::Runs(NativeTextRunError::Budget))
    );
    assert_eq!(build(&[], 1, 10, 100), Err(E::SourceBudget));
}
