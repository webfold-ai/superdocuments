mod common;
use common::*;
use superdocuments::graph::BBox;
use superdocuments::pdf::native_ocr::*;
struct Det {
    boxes: Vec<PixelBox>,
    calls: u32,
}
impl Detector for Det {
    fn identity(&self) -> &str {
        "fixture-det@1"
    }
    fn detect(
        &mut self,
        r: Raster<'_>,
        max: usize,
        b: Budget<'_>,
    ) -> Result<Vec<PixelBox>, StageRefusal> {
        assert_eq!(b.scope, "tenant.test");
        assert!(!b.expired());
        assert_eq!(
            (r.width, r.height, r.channels, r.pixels.len()),
            (8, 8, 1, 64)
        );
        assert!(max >= self.boxes.len());
        self.calls += 1;
        Ok(self.boxes.clone())
    }
}
struct Rec {
    calls: u32,
    fail_at: u32,
    slow: bool,
}
impl Recognizer for Rec {
    fn identity(&self) -> &str {
        "fixture-rec@1"
    }
    fn recognize(
        &mut self,
        l: LineRaster<'_>,
        max: usize,
        b: Budget<'_>,
    ) -> Result<String, StageRefusal> {
        assert_eq!(b.scope, "tenant.test");
        self.calls += 1;
        if self.slow {
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        if self.calls == self.fail_at {
            return Err(StageRefusal);
        }
        assert!(max >= 6);
        assert!(l.rows().all(|r| r == [128, 128, 128, 128]));
        Ok("中文".into())
    }
}
fn det() -> Det {
    Det {
        boxes: vec![
            PixelBox {
                left: 0,
                top: 0,
                right: 4,
                bottom: 4,
            },
            PixelBox {
                left: 4,
                top: 4,
                right: 8,
                bottom: 8,
            },
        ],
        calls: 0,
    }
}
fn rec() -> Rec {
    Rec {
        calls: 0,
        fail_at: 0,
        slow: false,
    }
}
fn scan() -> Vec<u8> {
    build(&[page(FULL_PAGE, None)])
}
#[test]
fn native_graph_provenance() {
    let pdf = build(&[page(None, Some("Born digital")), page(FULL_PAGE, None)]);
    let mut d = det();
    let mut r = rec();
    let o = extract_pdf_graph(
        &pdf,
        "tenant.test",
        Limits::default(),
        Some(&mut d),
        Some(&mut r),
    )
    .unwrap();
    assert_eq!(o.pages, [Status::BornDigital, Status::Recognized]);
    assert_eq!((d.calls, r.calls), (1, 2));
    assert!(o.graph.pages[0].regions[0].spans[0]
        .text
        .contains("Born digital"));
    assert_eq!(o.evidence.len(), 2);
    let term = o.receipt_term().unwrap();
    use wirefold::codec::syntax::{cerealize_term, decerealize_term};
    assert_eq!(decerealize_term(&cerealize_term(&term)).unwrap(), term);
    let a = &o.evidence[0];
    let b = &o.evidence[1];
    assert_eq!(
        (
            a.page,
            a.image_object,
            a.image_generation,
            a.width,
            a.height
        ),
        (2, 4, 0, 8, 8)
    );
    assert_eq!(a.page_bbox, BBox::new(0., 421., 297.5, 421.));
    assert_eq!(b.page_bbox, BBox::new(297.5, 0., 297.5, 421.));
    assert_eq!(a.raster_sha256, b.raster_sha256);
    assert_eq!(a.raster_sha256.len(), 64);
    assert_eq!(
        o.graph.pages[1].regions[a.region as usize].spans[0].bbox,
        Some(a.page_bbox)
    );
    #[cfg(feature = "docling")]
    {
        let json =
            serde_json::to_string(&superdocuments::docling::export::from_graph(&o.graph)).unwrap();
        assert!(json.contains("中文"));
    }
}
#[test]
fn missing_detector_no_false_success() {
    let o = extract_pdf_graph(&scan(), "tenant.test", Limits::default(), None, None).unwrap();
    assert_eq!(o.pages, [Status::Refused("no_detector")]);
    assert!(o.evidence.is_empty());
}
#[test]
fn no_image() {
    let mut d = det();
    let mut r = rec();
    let pdf = build(&[page(None, None)]);
    let o = extract_pdf_graph(
        &pdf,
        "tenant.test",
        Limits::default(),
        Some(&mut d),
        Some(&mut r),
    )
    .unwrap();
    assert_eq!(o.pages, [Status::Refused("no_paint")]);
    assert_eq!(d.calls, 0);
}
#[test]
fn mixed_stamp_retained_explicit_refusal() {
    let pdf = build(&[page(FULL_PAGE, Some(STAMP))]);
    let mut d = det();
    let mut r = rec();
    let o = extract_pdf_graph(
        &pdf,
        "tenant.test",
        Limits::default(),
        Some(&mut d),
        Some(&mut r),
    )
    .unwrap();
    assert_eq!(o.pages, [Status::Refused("unsupported_page_paint")]);
    assert!(o.graph.pages[0].regions[0].spans[0].text.contains(STAMP));
    assert_eq!(d.calls, 0);
}
#[test]
fn malformed_box_zero_calls() {
    let mut d = det();
    d.boxes[1].bottom = 9;
    let mut r = rec();
    let o = extract_pdf_graph(
        &scan(),
        "tenant.test",
        Limits::default(),
        Some(&mut d),
        Some(&mut r),
    )
    .unwrap();
    assert_eq!(o.pages, [Status::Refused("invalid_line_box")]);
    assert_eq!(r.calls, 0);
}
#[test]
fn recognizer_page_atomic() {
    let mut d = det();
    let mut r = rec();
    r.fail_at = 2;
    let o = extract_pdf_graph(
        &scan(),
        "tenant.test",
        Limits::default(),
        Some(&mut d),
        Some(&mut r),
    )
    .unwrap();
    assert_eq!(o.pages, [Status::Refused("recognizer_failed")]);
    assert!(o.evidence.is_empty());
    assert!(o.graph.pages[0]
        .regions
        .iter()
        .all(|r| matches!(r.source, superdocuments::graph::Source::Native { .. })));
}
#[test]
fn raster_and_crop_limits() {
    let mut d = det();
    let mut r = rec();
    let mut limits = Limits::default();
    limits.pixels_per_page = 63;
    let o = extract_pdf_graph(&scan(), "tenant.test", limits, Some(&mut d), Some(&mut r)).unwrap();
    assert_eq!(o.pages, [Status::Refused("raster_limit")]);
    assert_eq!(d.calls, 0);
    limits.pixels_per_page = 64;
    limits.crop_pixels_per_page = 31;
    let o = extract_pdf_graph(&scan(), "tenant.test", limits, Some(&mut d), Some(&mut r)).unwrap();
    assert_eq!(o.pages, [Status::Refused("crop_limit")]);
    assert_eq!(r.calls, 0);
}
#[test]
fn timeout_refuses() {
    let mut d = det();
    let mut r = rec();
    r.slow = true;
    let mut limits = Limits::default();
    limits.timeout = std::time::Duration::from_millis(15);
    let o = extract_pdf_graph(&scan(), "tenant.test", limits, Some(&mut d), Some(&mut r)).unwrap();
    assert_eq!(o.pages, [Status::Refused("deadline")]);
    assert!(o.evidence.is_empty());
}

// Exact xref fixture with configurable content and image dictionary, no repair path.
fn custom_pdf(resources: &str, paint: &str, image_options: &str) -> Vec<u8> {
    let mut image=format!("<< /Type /XObject /Subtype /Image /Width 8 /Height 8 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 64 {image_options} >>\nstream\n").into_bytes();
    image.extend([128u8; 64]);
    image.extend(b"\nendstream");
    let objects=vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 595 842] >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /XObject << {resources} >> >> >>").into_bytes(),
        image,
        format!("<< /Length {} >>\nstream\n{paint}\nendstream",paint.len()).into_bytes(),
    ];
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (idx, obj) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend(format!("{} 0 obj\n", idx + 1).as_bytes());
        bytes.extend(obj);
        bytes.extend(b"\nendobj\n");
    }
    let xref = bytes.len();
    bytes.extend(b"xref\n0 6\n0000000000 65535 f \n");
    for off in offsets {
        bytes.extend(format!("{off:010} 00000 n \n").as_bytes());
    }
    bytes.extend(
        format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    bytes
}
#[test]
fn direct_paint_conservative_refusals() {
    for (resources, paint, options, want) in [
        (
            "/Im0 4 0 R /Im1 4 0 R",
            "q 595 0 0 842 0 0 cm /Im0 Do Q",
            "",
            "multiple_xobjects",
        ),
        (
            "/Im0 4 0 R",
            "q 595 0 0 842 0 0 cm /Im0 Do /Im0 Do Q",
            "",
            "multiple_paints",
        ),
        (
            "/Im0 4 0 R",
            "q 595 0 0 842 0 0 cm /Im0 Do Q",
            "/Filter /DCTDecode",
            "unsupported_image_encoding",
        ),
        (
            "/Im0 4 0 R",
            "q 595 1 0 842 0 0 cm /Im0 Do Q",
            "",
            "unsupported_page_transform",
        ),
        (
            "/Im0 4 0 R",
            "q 595 + 0 842 0 0 cm /Im0 Do Q",
            "",
            "graphics_matrix",
        ),
        (
            "/Im0 4 0 R",
            "q 595 0 0 842 0 0 cm /Im0 Do Q",
            "/Decode [1 0]",
            "unsupported_image_encoding",
        ),
    ] {
        let pdf = custom_pdf(resources, paint, options);
        let mut d = det();
        let mut r = rec();
        let o = extract_pdf_graph(
            &pdf,
            "tenant.test",
            Limits::default(),
            Some(&mut d),
            Some(&mut r),
        )
        .unwrap();
        assert_eq!(o.pages, [Status::Refused(want)], "{paint} {options}");
        assert_eq!(d.calls, 0);
        assert!(o.evidence.is_empty());
    }
}

#[test]
fn original_born_digital_pdf_retains_native_text_and_never_invokes_ocr() {
    let pdf = include_bytes!("fixtures/reportlab-invoice.pdf");
    let expected = superdocuments::pdf::extract_pages_markdown(pdf).unwrap();
    let mut d = det();
    let mut r = rec();
    let output = extract_pdf_graph(
        pdf,
        "tenant.test",
        Limits::default(),
        Some(&mut d),
        Some(&mut r),
    )
    .unwrap();
    assert!(!expected.is_empty());
    assert!(output.pages.iter().all(|p| *p == Status::BornDigital));
    assert_eq!((d.calls, r.calls), (0, 0));
    assert!(output.evidence.is_empty());
    for (page, text) in output.graph.pages.iter().zip(&expected) {
        assert_eq!(
            page.regions
                .iter()
                .flat_map(|r| &r.spans)
                .map(|s| s.text.as_str())
                .collect::<String>(),
            *text
        );
    }
}
