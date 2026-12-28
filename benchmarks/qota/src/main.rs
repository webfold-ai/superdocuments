// Rust driver for the pinned vendor ONNX graph, using the already installed
// ORT 1.21 C++ runtime only as an independent oracle. Not the deployment engine.
use apeiron::crypto::sha256::sha256;
use ort::{session::Session, value::Tensor};
use std::{fs, path::Path, time::Instant};
use wirefold::codec::syntax::{Atom, Surface, SyntaxTerm, parse_surface, parse_yaml};
fn dictionary(p: &Path) -> Result<Vec<String>, String> {
    let raw = fs::read_to_string(p).map_err(|e| e.to_string())?;
    if p.extension().and_then(|x| x.to_str()) == Some("json") {
        let tree = parse_surface(Surface::Json, &raw).map_err(|e| format!("{e:?}"))?;
        let SyntaxTerm::Bu(fields) = tree else {
            return Err("mapping".into());
        };
        let Some((_, SyntaxTerm::Fourth(vals))) =
            fields.iter().find(|(k, _)| k == "character_list")
        else {
            return Err("character_list".into());
        };
        if vals.len() != 30246 {
            return Err("unexpected Qota dictionary length".into());
        }
        let mut labels = Vec::with_capacity(vals.len());
        let mut seen = std::collections::BTreeSet::new();
        for (i, v) in vals.iter().enumerate() {
            let SyntaxTerm::B(Atom::Str(s)) = v else {
                return Err(format!("non-string class {i}"));
            };
            if s.is_empty() || s.len() > 64 || !seen.insert(s.clone()) {
                return Err(format!("invalid class {i}"));
            }
            if i == 0 {
                if s != "blank" {
                    return Err("missing blank".into());
                }
                labels.push(String::new())
            } else {
                labels.push(s.clone())
            }
        }
        if labels.last().is_none_or(|v| v != " ") {
            return Err("missing declared space".into());
        }
        return Ok(labels);
    }
    // Anchors are in the unrelated backend config, not in PostProcess. Parse
    // exactly the final declared document block, no line skipping or normalization.
    let (_, block) = raw.split_once("\nPostProcess:\n").ok_or("postprocess")?;
    let tree = parse_yaml(block).map_err(|e| format!("{e:?}"))?;
    let SyntaxTerm::Bu(fields) = tree else {
        return Err("mapping".into());
    };
    let Some((_, SyntaxTerm::Fourth(vals))) = fields.iter().find(|(k, _)| k == "character_dict")
    else {
        return Err("dictionary".into());
    };
    let mut out = vec![String::new()];
    for (i, v) in vals.iter().enumerate() {
        let s = match v {
            SyntaxTerm::B(Atom::Str(s) | Atom::Num(s)) => s.clone(),
            x => return Err(format!("unsupported dict scalar {i} {x:?}")),
        };
        if s.is_empty() || s.len() > 64 {
            return Err(format!("invalid label {s:?}"));
        }
        out.push(s);
    }
    // PaddleX CTCLabelDecode default use_space_char=true: append ASCII space.
    out.push(" ".into());
    Ok(out)
}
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
fn ctc(rows: &[f32], n: usize, labels: &[String]) -> Result<String, String> {
    if n != labels.len() || rows.len() % n != 0 || n == 0 {
        return Err(format!("class count: {n} vs {}", labels.len()));
    }
    let mut s = String::new();
    let mut prev = 0;
    for row in rows.chunks_exact(n) {
        let mut best = (f32::NEG_INFINITY, 0);
        for (i, &x) in row.iter().enumerate() {
            if !x.is_finite() {
                return Err("nonfinite".into());
            }
            if x > best.0 {
                best = (x, i)
            }
        }
        if best.1 != 0 && best.1 != prev {
            s.push_str(&labels[best.1])
        }
        prev = best.1;
    }
    Ok(s)
}
fn edit(a: &str, b: &str) -> usize {
    let b = b.chars().collect::<Vec<_>>();
    let mut d = (0..=b.len()).collect::<Vec<_>>();
    for (i, c) in a.chars().enumerate() {
        let mut e = vec![0; b.len() + 1];
        e[0] = i + 1;
        for (j, &y) in b.iter().enumerate() {
            e[j + 1] = (e[j] + 1).min(d[j + 1] + 1).min(d[j] + usize::from(c != y));
        }
        d = e;
    }
    d[b.len()]
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().collect::<Vec<_>>();
    if args.len() != 4 {
        return Err("model yaml tsv".into());
    }
    if args[3] == "dict-only" {
        let labels = dictionary(Path::new(&args[2]))?;
        for (name, l, h) in [
            ("Han", 0x3400, 0x9fff),
            ("Kana", 0x3040, 0x30ff),
            ("Hangul", 0xac00, 0xd7af),
            ("Cyrillic", 0x0400, 0x052f),
            ("Devanagari", 0x0900, 0x097f),
            ("Bengali", 0x0980, 0x09ff),
            ("Gurmukhi", 0x0a00, 0x0a7f),
            ("Gujarati", 0x0a80, 0x0aff),
            ("Odia", 0x0b00, 0x0b7f),
            ("Tamil", 0x0b80, 0x0bff),
            ("Telugu", 0x0c00, 0x0c7f),
            ("Kannada", 0x0c80, 0x0cff),
            ("Malayalam", 0x0d00, 0x0d7f),
        ] {
            println!(
                "{name} {}",
                labels
                    .iter()
                    .filter(|s| s
                        .chars()
                        .next()
                        .is_some_and(|c| (l..=h).contains(&(c as u32))))
                    .count()
            )
        }
        return Ok(());
    }
    let ort_path = std::env::var("ORT_DYLIB_PATH")
        .unwrap_or_else(|_| "/usr/lib/x86_64-linux-gnu/libonnxruntime.so.1.21".into());
    ort::init_from(ort_path).commit()?;
    let model_bytes = fs::read(&args[1])?;
    let digest = sha256(&model_bytes)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect::<String>();
    if !matches!(
        digest.as_str(),
        "27ccd15d20a753652273a49e36b75530477687738dd503edce5f4e2b819a4d36"
            | "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634"
            | "92f0b7785e64fc9090106a241cf4c1eb97472824558272751b88a2a4476d3a08"
            | "9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6"
    ) {
        return Err("unexpected checkpoint identity".into());
    }
    eprintln!("model SHA256 {digest}");
    let labels = dictionary(Path::new(&args[2]))?;
    eprintln!("dict {}", labels.len());
    let ses = Session::builder()?
        .with_intra_threads(2)?
        .commit_from_memory(&model_bytes)?;
    eprintln!("inputs={:?} outputs={:?}", ses.inputs, ses.outputs);
    let mut chars = 0;
    let mut errors = 0;
    let mut failures = 0;
    let mut inference = 0.;
    for line in fs::read_to_string(&args[3])?.lines() {
        let (path, truth) = line.split_once('\t').ok_or("manifest")?;
        chars += truth.chars().count();
        let pixels = fs::read(path)?;
        let (w, h, p) = pgm(&pixels)?;
        let (ww, data) = input(w, h, p)?;
        let t = Instant::now();
        let outputs = ses.run(ort::inputs![Tensor::from_array((
            [1usize, 3, 48, ww],
            data
        ))?]?)?;
        inference += t.elapsed().as_secs_f64();
        let (shape, v) = outputs[0].try_extract_raw_tensor::<f32>()?;
        if shape.len() != 3 || shape[0] != 1 {
            return Err(format!("shape {shape:?}").into());
        }
        let n = shape[2] as usize;
        if std::env::var_os("PP_SAVE_TENSOR").is_some() {
            let mut b = Vec::with_capacity(v.len() * 4);
            for &z in v {
                b.extend_from_slice(&z.to_le_bytes())
            }
            fs::write("vendor-output.f32", b)?;
            fs::write("vendor-output-shape.txt", format!("{:?}\n", shape))?;
        }
        if n == labels.len() + 1 {
            return Err(
                "one additional output class: inspect official space rule before admission".into(),
            );
        }
        match ctc(v, n, &labels) {
            Ok(s) => {
                errors += edit(truth, &s);
                println!("{truth}\t{s}")
            }
            Err(e) => {
                failures += 1;
                errors += truth.chars().count();
                println!("{truth}\tREFUSED {e}")
            }
        }
    }
    println!("chars {chars} edits {errors} failures {failures} inference_sec {inference:.6}");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ctc_repeats_and_blank() {
        let l = vec!["".into(), "中".into(), "文".into()];
        let f = vec![0., 1., 0., 0., 1., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1.];
        assert_eq!(ctc(&f, 3, &l).unwrap(), "中中文");
    }
}
#[cfg(test)]
mod yaml_regression {
    use super::*;
    #[test]
    fn exact_ideographic_space_in_list() {
        let d = parse_yaml("character_dict:\n- 　\n- \u{a0}\n- ' '\n- '~'\n- '0'\n").unwrap();
        let SyntaxTerm::Bu(f) = d else { panic!("dict") };
        let SyntaxTerm::Fourth(v) = &f[0].1 else {
            panic!("list")
        };
        let x = |s: &str| SyntaxTerm::B(Atom::Str(s.into()));
        assert_eq!(*v, vec![x("\u{3000}"), x("\u{a0}"), x(" "), x("~"), x("0")]);
    }
}
