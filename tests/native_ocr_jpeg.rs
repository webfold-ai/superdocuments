//! Native mount admission for the actual Transcode baseline JPEG path.
#![cfg(feature = "images")]
use superdocuments::pdf::native_ocr::*;

fn fixture(jpeg: &[u8], width: u32, height: u32, cs: &str, paint: &str, extras: &str) -> Vec<u8> {
    let mut image = format!(
        "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /{cs} /BitsPerComponent 8 /Filter /DCTDecode /Length {} {extras} >>\nstream\n", jpeg.len()
    ).into_bytes();
    image.extend(jpeg);
    image.extend(b"\nendstream");
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 595 842] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /XObject << /Im0 4 0 R >> >> >>".to_vec(),
        image,
        format!("<< /Length {} >>\nstream\n{paint}\nendstream", paint.len()).into_bytes(),
    ];
    let mut b = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, object) in objects.iter().enumerate() {
        offsets.push(b.len());
        b.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        b.extend(object);
        b.extend(b"\nendobj\n");
    }
    let xref = b.len();
    b.extend(b"xref\n0 6\n0000000000 65535 f \n");
    for x in offsets {
        b.extend(format!("{x:010} 00000 n \n").as_bytes());
    }
    b.extend(format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    b
}
const PAINT: &str = "q 595 0 0 842 0 0 cm /Im0 Do Q";
fn encoded() -> Vec<u8> {
    let raw: Vec<_> = (0..64)
        .flat_map(|i| [i * 3, 32 + i, 180 - i, 255])
        .collect();
    transcode::jpeg::encode(8, 8, &raw, 90).unwrap()
}
struct DetectorProbe {
    calls: usize,
    expected: Vec<u8>,
}
impl Detector for DetectorProbe {
    fn identity(&self) -> &str {
        "test-decoder-output@1"
    }
    fn detect(
        &mut self,
        r: Raster<'_>,
        _: usize,
        _: Budget<'_>,
    ) -> Result<Vec<PixelBox>, StageRefusal> {
        self.calls += 1;
        assert_eq!((r.width, r.height, r.channels), (8, 8, 3));
        assert_eq!(r.pixels, self.expected);
        Ok(vec![PixelBox {
            left: 0,
            top: 0,
            right: 8,
            bottom: 8,
        }])
    }
}
struct RecProbe(usize);
impl Recognizer for RecProbe {
    fn identity(&self) -> &str {
        "test-recognizer@1"
    }
    fn recognize(
        &mut self,
        l: LineRaster<'_>,
        _: usize,
        _: Budget<'_>,
    ) -> Result<String, StageRefusal> {
        self.0 += 1;
        assert_eq!(l.channels(), 3);
        assert_eq!(l.rows().count(), 8);
        Ok("test fixture".into())
    }
}
fn probes(jpeg: &[u8]) -> (DetectorProbe, RecProbe) {
    let bytes = transcode::jpeg::decode(jpeg).unwrap().pixels;
    (
        DetectorProbe {
            calls: 0,
            expected: bytes
                .chunks_exact(4)
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect(),
        },
        RecProbe(0),
    )
}
#[test]
fn exact_direct_jpeg_reaches_native_graph_boundary() {
    let jpeg = encoded();
    let (mut d, mut r) = probes(&jpeg);
    let pdf = fixture(&jpeg, 8, 8, "DeviceRGB", PAINT, "");
    let out = extract_pdf_graph(
        &pdf,
        "synthetic-test",
        Limits::default(),
        Some(&mut d),
        Some(&mut r),
    )
    .unwrap();
    assert_eq!(out.pages, [Status::Recognized]);
    assert_eq!((d.calls, r.0), (1, 1));
    assert_eq!(out.evidence.len(), 1);
    assert_eq!(
        (
            out.evidence[0].width,
            out.evidence[0].height,
            out.evidence[0].channels
        ),
        (8, 8, 3)
    );
    assert_eq!(out.evidence[0].image_object, 4);
    assert_eq!(
        out.evidence[0].page_bbox,
        superdocuments::graph::BBox::new(0., 0., 595., 842.)
    );
    assert_eq!(
        out.evidence[0].raster_sha256,
        apeiron::crypto::sha256::sha256(&d.expected)
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>()
    );
    assert_eq!(
        out.evidence[0].source_sha256,
        apeiron::crypto::sha256::sha256(&pdf)
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>()
    );
}
#[test]
fn unsupported_header_mask_and_paint_never_reach_detector() {
    let jpeg = encoded();
    let mut wrong_frame = jpeg.clone();
    let i = wrong_frame
        .windows(2)
        .position(|b| b == [0xff, 0xc0])
        .unwrap();
    wrong_frame[i + 1] = 0xc2; // progressive unsupported, not a new decoder
    let mut no_eoi = jpeg.clone();
    no_eoi.truncate(no_eoi.len() - 2);
    for (raw, w, h, cs, paint, extra, reason) in [
        (
            &jpeg,
            9,
            8,
            "DeviceRGB",
            PAINT,
            "",
            "unsupported_image_encoding",
        ),
        (
            &jpeg,
            8,
            8,
            "DeviceGray",
            PAINT,
            "",
            "unsupported_image_encoding",
        ),
        (
            &wrong_frame,
            8,
            8,
            "DeviceRGB",
            PAINT,
            "",
            "unsupported_image_encoding",
        ),
        (
            &no_eoi,
            8,
            8,
            "DeviceRGB",
            PAINT,
            "",
            "unsupported_image_encoding",
        ),
        (
            &jpeg,
            8,
            8,
            "DeviceRGB",
            PAINT,
            "/Decode [1 0 1 0 1 0]",
            "unsupported_image_encoding",
        ),
        (
            &jpeg,
            8,
            8,
            "DeviceRGB",
            "q 595 0 0 842 0 0 cm /Im0 Do /Im0 Do Q",
            "",
            "multiple_paints",
        ),
    ] {
        let (mut d, mut r) = probes(&jpeg);
        let pdf = fixture(raw, w, h, cs, paint, extra);
        let o = extract_pdf_graph(
            &pdf,
            "synthetic-test",
            Limits::default(),
            Some(&mut d),
            Some(&mut r),
        )
        .unwrap();
        assert_eq!(o.pages, [Status::Refused(reason)]);
        assert_eq!((d.calls, r.0), (0, 0));
        assert!(o.evidence.is_empty());
    }
}
#[test]
fn jpeg_pixel_budget_precedes_decode() {
    let jpeg = encoded();
    let (mut d, mut r) = probes(&jpeg);
    let pdf = fixture(&jpeg, 8, 8, "DeviceRGB", PAINT, "");
    let mut limits = Limits::default();
    limits.pixels_per_page = 63;
    let o = extract_pdf_graph(&pdf, "synthetic-test", limits, Some(&mut d), Some(&mut r)).unwrap();
    assert_eq!(o.pages, [Status::Refused("raster_limit")]);
    assert_eq!((d.calls, r.0), (0, 0));
}
