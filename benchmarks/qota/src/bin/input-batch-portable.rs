fn pgm(bytes: &[u8]) -> Result<(usize, usize, &[u8]), String> {
    let mut pos = 0usize;
    let mut next = || -> Result<&[u8], String> {
        while bytes.get(pos).is_some_and(|x| x.is_ascii_whitespace()) {
            pos += 1
        }
        let start = pos;
        while bytes.get(pos).is_some_and(|x| !x.is_ascii_whitespace()) {
            pos += 1
        }
        bytes
            .get(start..pos)
            .filter(|x| !x.is_empty())
            .ok_or("header".into())
    };
    if next()? != b"P5" {
        return Err("P5".into());
    }
    let parse = |x: &[u8]| {
        std::str::from_utf8(x)
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or_else(|| "size".to_string())
    };
    let w = parse(next()?)?;
    let h = parse(next()?)?;
    if next()? != b"255" || bytes.get(pos) != Some(&b'\n') {
        return Err("header".into());
    }
    pos += 1;
    if w == 0 || h == 0 || w > 8192 || h > 1024 || w.checked_mul(h) != Some(bytes.len() - pos) {
        return Err("raster".into());
    }
    Ok((w, h, &bytes[pos..]))
}
fn input(w: usize, h: usize, p: &[u8]) -> Result<(usize, Vec<f32>), String> {
    let rw = ((48 * w + h - 1) / h).max(1);
    if rw > 3200 {
        return Err("width cap".into());
    }
    let width = rw.max(320);
    let mut data = vec![0.; 3 * 48 * width];
    // Standard PaddleOCR rec resize normalization. Exact gray channel replicate,
    // bilinear center-aligned resize with border replication. Trailing pad zero.
    for y in 0..48 {
        let sy = ((y as f64 + 0.5) * h as f64 / 48. - 0.5).clamp(0., h as f64 - 1.);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(h - 1);
        let fy = sy - y0 as f64;
        for x in 0..rw {
            let sx = ((x as f64 + 0.5) * w as f64 / rw as f64 - 0.5).clamp(0., w as f64 - 1.);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(w - 1);
            let fx = sx - x0 as f64;
            let a = (1. - fy) * ((1. - fx) * p[y0 * w + x0] as f64 + fx * p[y0 * w + x1] as f64)
                + fy * ((1. - fx) * p[y1 * w + x0] as f64 + fx * p[y1 * w + x1] as f64);
            let v = (a.round() / 127.5 - 1.) as f32;
            for c in 0..3 {
                data[c * 48 * width + y * width + x] = v;
            }
        }
    }
    Ok((width, data))
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let data = std::fs::read_to_string("manifest.tsv")?;
    std::fs::create_dir_all("nchw")?;
    let mut manifest = String::new();
    for (i, l) in data.lines().enumerate() {
        let (path, truth) = l.split_once('\t').ok_or("manifest")?;
        let p = std::fs::read(path)?;
        let (w, h, x) = pgm(&p)?;
        let (ww, a) = input(w, h, x)?;
        let mut b = Vec::with_capacity(a.len() * 4);
        for v in a {
            b.extend_from_slice(&v.to_le_bytes())
        }
        let f = std::env::current_dir()?
            .join("nchw")
            .join(format!("{i:03}.f32"));
        std::fs::write(&f, b)?;
        manifest.push_str(&format!("{}\t{ww}\t{truth}\n", f.display()));
    }
    std::fs::write("nchw-manifest.tsv", manifest)?;
    Ok(())
}
