//! Build an image-only, uncompressed PDF from an authored gray8 raster.
//! Optional fixture generator only; never used in the native OCR runtime.
use std::{fs, io, path::Path};
fn main() -> io::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 5 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: multiband_fixture GRAY8 WIDTH HEIGHT OUTPUT.pdf",
        ));
    }
    let (w, h) = (
        a[2].parse::<u32>().map_err(io::Error::other)?,
        a[3].parse::<u32>().map_err(io::Error::other)?,
    );
    let pixels = fs::read(&a[1])?;
    if w == 0
        || h == 0
        || (w as usize).checked_mul(h as usize) != Some(pixels.len())
        || pixels.len() > 16_000_000
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid gray8 raster",
        ));
    }
    let mut image=format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent 8 /Length {} >>\nstream\n",pixels.len()).into_bytes();
    image.extend(pixels);
    image.extend(b"\nendstream");
    let draw = format!("q {w} 0 0 {h} 0 0 cm /Im0 Do Q");
    let stream = format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()).into_bytes();
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 {w} {h}] >>").into_bytes(),
        b"<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /XObject << /Im0 4 0 R >> >> >>".to_vec(),
        image,
        stream,
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        pdf.extend(object);
        pdf.extend(b"\nendobj\n");
    }
    let xref = pdf.len();
    pdf.extend(b"xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        pdf.extend(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend(
        format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    fs::write(Path::new(&a[4]), pdf)
}
