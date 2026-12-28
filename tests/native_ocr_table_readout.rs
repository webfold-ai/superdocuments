//! Actual PDF parser/decoder -> source-bound cell observation qualification.
//! Stages are deterministic probes, not a recognition accuracy benchmark.
//! These integration tests were prepared, but not executed: the temporary
//! executor reset while fetching the exact locked dependency closure.
use superdocuments::{graph::BBox, pdf::native_ocr::*};
use wirefold::codec::syntax::{cerealize_term, decerealize_term, SyntaxTerm as T, Atom};

fn b(left: u32, top: u32, right: u32, bottom: u32) -> PixelBox {
    PixelBox { left, top, right, bottom }
}
fn pixels(open: bool) -> Vec<u8> {
    let mut p = vec![255; 160 * 160];
    for y in 16..=144 {
        for x in 16..=144 {
            if (!open && y == 16) || [80, 144].contains(&y)
                || [16, 144].contains(&x) || (x == 80 && y >= 80)
            {
                p[y * 160 + x] = 0;
            }
        }
    }
    p
}
fn fixture(samples: &[u8], color_space: &str, filter: &str, paint: &str) -> Vec<u8> {
    fixture_dims(samples,160,160,color_space,filter,paint)
}
fn fixture_dims(samples:&[u8],width:u32,height:u32,color_space:&str,filter:&str,paint:&str)->Vec<u8>{
    let mut image = format!(
        "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /{color_space} /BitsPerComponent 8 /Length {} {filter} >>\nstream\n",
        samples.len()
    ).into_bytes();
    image.extend(samples);
    image.extend(b"\nendstream");
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 320 320] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /XObject << /Im0 4 0 R >> >> >>".to_vec(),
        image,
        format!("<< /Length {} >>\nstream\n{paint}\nendstream", paint.len()).into_bytes(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(b"xref\n0 6\n0000000000 65535 f \n");
    for x in offsets {
        out.extend(format!("{x:010} 00000 n \n").as_bytes());
    }
    out.extend(format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    out
}
struct Det { boxes: Vec<PixelBox>, calls: usize, channels: u8 }
impl Detector for Det {
    fn identity(&self) -> &str { "fixture/det" }
    fn detect(&mut self, r: Raster<'_>, _: usize, _: Budget<'_>) -> Result<Vec<PixelBox>, StageRefusal> {
        assert_eq!((r.width, r.height, r.channels), (160, 160, self.channels));
        self.calls += 1;
        Ok(self.boxes.clone())
    }
}
struct Rec { calls: usize, channels: u8 }
impl Recognizer for Rec {
    fn identity(&self) -> &str { "fixture/rec" }
    fn recognize(&mut self, r: LineRaster<'_>, _: usize, _: Budget<'_>) -> Result<String, StageRefusal> {
        assert_eq!(r.channels(), self.channels);
        assert_eq!(r.rows().count(), 6);
        self.calls += 1;
        Ok("observed fixture".into())
    }
}
const PAINT: &str = "q 320 0 0 320 0 0 cm /Im0 Do Q";
fn run(pdf: &[u8], boxes: Vec<PixelBox>, channels: u8) -> (std::io::Result<SourceBoundTableReadout>, usize, usize) {
    let mut d = Det { boxes, calls: 0, channels };
    let mut r = Rec { calls: 0, channels };
    let out = extract_pdf_table_readout(pdf, 1, b(0, 0, 160, 160), "fixture", Limits::default(), &mut d, &mut r);
    (out, d.calls, r.calls)
}
fn sha(x: &[u8]) -> String {
    apeiron::crypto::sha256::sha256(x).iter().map(|v| format!("{v:02x}")).collect()
}
#[test]
fn actual_pdf_source_binding_and_unknown_cell() {
    let pdf = fixture(&pixels(false), "DeviceGray", "", PAINT);
    let (out, d, r) = run(&pdf, vec![b(25,25,60,31), b(25,100,60,106)], 1);
    let o = out.unwrap();
    assert_eq!((d,r), (1,2));
    assert_eq!(o.page(), 1);
    assert_eq!(o.source_sha256(), sha(&pdf));
    assert_eq!(o.point_bbox(b(25,25,60,31)), Some(BBox::new(50.,258.,70.,12.)));
    assert_eq!(o.readout().status(), &TableReadoutStatus::ObservedLines);
    assert_eq!(o.readout().geometry().spans().len(), 3);
    assert_eq!(o.readout().observed_lines()[2], None);
    let t = o.receipt_term();
    assert_eq!(decerealize_term(&cerealize_term(&t)).unwrap(), t);
    let T::Bu(fields) = t else { panic!() };
    assert_eq!(fields.iter().find(|x| x.0=="image_object").unwrap().1, T::B(Atom::Num("4".into())));
}
#[test]
fn unsupported_paint_and_crossing_are_refused() {
    let pdf = fixture(&pixels(false), "DeviceGray", "", "q 320 0 0 320 0 0 cm /Im0 Do Q 1 1 m 5 5 l S");
    let (out,d,r) = run(&pdf, vec![b(25,25,60,31)], 1);
    assert!(out.is_err());
    assert_eq!((d,r),(0,0));
    let pdf = fixture(&pixels(false), "DeviceGray", "", PAINT);
    let (out,d,r) = run(&pdf, vec![b(70,100,90,106)], 1);
    assert!(matches!(out.unwrap().readout().status(), TableReadoutStatus::Refused(_)));
    assert_eq!((d,r),(1,0));
}
#[test]
fn open_frame_never_invents_text() {
    let pdf = fixture(&pixels(true), "DeviceGray", "", PAINT);
    let (out,d,r) = run(&pdf, vec![b(25,25,60,31)], 1);
    assert_eq!((d,r),(0,0));
    if let Ok(o) = out {
        assert_eq!(o.readout().status(), &TableReadoutStatus::GeometryUnresolved);
        assert!(o.readout().geometry().spans().is_empty());
    }
}
#[cfg(feature="images")]
#[test]
fn actual_transcode_jpeg_merged_frame() {
    let rgba: Vec<_> = pixels(false).into_iter().flat_map(|v| [v,v,v,255]).collect();
    let jpg = transcode::jpeg::encode(160,160,&rgba,100).unwrap();
    let pdf = fixture(&jpg, "DeviceRGB", "/Filter /DCTDecode", PAINT);
    let (out,d,r) = run(&pdf, vec![b(25,25,60,31)], 3);
    let o = out.unwrap();
    assert_eq!((d,r),(1,1));
    assert_eq!(o.readout().geometry().spans().len(),3);
    assert_eq!(o.readout().status(),&TableReadoutStatus::ObservedLines);
}

#[test]
fn mixed_page_detector_lines_do_not_discard_table_evidence() {
    let pdf = fixture(&pixels(false), "DeviceGray", "", PAINT);
    let (out,d,r)=run(&pdf, vec![b(1,1,12,7), b(25,40,60,46), b(25,25,60,31), b(1,148,100,154)],1);
    let o=out.unwrap();
    assert_eq!((d,r),(1,2));
    assert_eq!(o.readout().status(), &TableReadoutStatus::ObservedLines);
    assert_eq!(o.readout().outside_line_count(),Some(2));
    assert_eq!(o.readout().observed_lines()[0].as_ref().unwrap()[0].rect,b(25,25,60,31));
    assert_eq!(o.readout().observed_lines()[0].as_ref().unwrap()[1].rect,b(25,40,60,46));
    assert_eq!(o.readout().observed_lines()[1],None);
    let (out,d,r)=run(&pdf,vec![b(1,1,12,7),b(1,12,30,18)],1);
    assert_eq!((d,r),(1,0));
    let out=out.unwrap();
    assert_eq!(out.readout().status(), &TableReadoutStatus::Refused("unowned_or_crossing_line"));
    assert!(out.readout().observed_lines().iter().all(Option::is_none));
}


#[test]
fn actual_pdf_discovery_binds_separate_component_regions() {
    let mut p=vec![255;340*340];
    for (x,y) in [(16,24),(176,24),(16,184)] {
        for dy in 0..=128 {for dx in 0..=128{
            if [0,64,128].contains(&dx)||[0,64,128].contains(&dy){p[(y+dy)*340+x+dx]=0;}
        }}
    }
    let pdf=fixture_dims(&p,340,340,"DeviceGray","",PAINT);
    let out=discover_pdf_table_regions(&pdf,1,b(0,0,340,340),"fixture",Limits::default()).unwrap();
    assert_eq!(out.source_sha256(),sha(&pdf));
    assert_eq!(out.page(),1);
    assert_eq!(out.discovery().candidates().iter().map(|c|c.region()).collect::<Vec<_>>(),
        [b(16,24,145,153),b(176,24,305,153),b(16,184,145,313)]);
    for c in out.discovery().candidates() {
        assert_eq!(c.geometry().unwrap().spans().len(),4);
        assert!(out.point_bbox(c.region()).is_some());
    }
    let term=out.receipt_term();
    assert_eq!(decerealize_term(&cerealize_term(&term)).unwrap(),term);
    let T::Bu(fields)=term else{panic!()};
    assert_eq!(fields.iter().find(|f|f.0=="image_object").unwrap().1,T::B(Atom::Num("4".into())));
    let bad=fixture_dims(&p,340,340,"DeviceGray","","q 320 0 0 320 0 0 cm /Im0 Do Q 1 1 m 5 5 l S");
    assert!(discover_pdf_table_regions(&bad,1,b(0,0,340,340),"fixture",Limits::default()).is_err());
}

