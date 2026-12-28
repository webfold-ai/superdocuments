use ocr_pretrained_admission::{AdmittedModel, ModelKind, PinnedDictionary};
use std::{fs, path::Path, time::Instant};
fn main() -> Result<(), String> {
    let args = std::env::args().collect::<Vec<_>>();
    if args.len() != 4 {
        return Err("medium_native (rec|det) model-root manifest".into());
    }
    let root = Path::new(&args[2]);
    let b = fs::read(root.join("inference.onnx")).map_err(|e| e.to_string())?;
    let kind = match args[1].as_str() {
        "det" => ModelKind::MediumDetector,
        "small-det" => ModelKind::SmallDetector,
        "korean" => ModelKind::KoreanRecognizer,
        "cyrillic" => ModelKind::CyrillicRecognizer,
        "devanagari" => ModelKind::DevanagariRecognizer,
        _ => ModelKind::MediumRecognizer,
    };
    let t = Instant::now();
    let mdl = AdmittedModel::admit(&b, kind)?;
    let p = mdl.prepare()?;
    println!(
        "MODEL_INIT {} {:.6}",
        p.identity(),
        t.elapsed().as_secs_f64()
    );
    if matches!(args[1].as_str(), "det" | "small-det") {
        let mut total = 0.;
        for line in fs::read_to_string(&args[3])
            .map_err(|e| e.to_string())?
            .lines()
        {
            let f = line.split('\t').collect::<Vec<_>>();
            let h = f[1].parse::<usize>().map_err(|_| "height")?;
            let w = f[2].parse::<usize>().map_err(|_| "width")?;
            let b = fs::read(f[0]).map_err(|e| e.to_string())?;
            if b.len() != 3 * h * w * 4 {
                return Err("det extent".into());
            }
            let x = b
                .chunks_exact(4)
                .map(|v| f32::from_le_bytes(v.try_into().unwrap()))
                .collect::<Vec<_>>();
            let t = Instant::now();
            let y = p.detector_map(x, h, w, true)?;
            let sec = t.elapsed().as_secs_f64();
            total += sec;
            let out = Path::new(f[0]).with_extension("native-map.f32");
            fs::write(
                &out,
                y.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(),
            )
            .map_err(|e| e.to_string())?;
            println!("DET {} {}x{} {:.6}s {}", out.display(), h, w, sec, y.len());
        }
        println!("DET_FINAL infer_s={total:.6}");
    } else {
        let dict = fs::read(root.join("inference.yml")).map_err(|e| e.to_string())?;
        let dict = PinnedDictionary::admit(&dict, kind)?;
        println!("DICT {}", dict.identity());
        for line in fs::read_to_string(&args[3])
            .map_err(|e| e.to_string())?
            .lines()
        {
            let (path, truth) = line.split_once('\t').ok_or("rec manifest")?;
            let b = fs::read(path).map_err(|e| e.to_string())?;
            let mut i = 0;
            let mut tok = || -> Result<&[u8], String> {
                while b.get(i).is_some_and(|v| v.is_ascii_whitespace()) {
                    i += 1
                }
                let s = i;
                while b.get(i).is_some_and(|v| !v.is_ascii_whitespace()) {
                    i += 1
                }
                if s == i {
                    Err("pgm".into())
                } else {
                    Ok(&b[s..i])
                }
            };
            if tok()? != b"P5" {
                return Err("pgm".into());
            }
            let n = |x: &[u8]| {
                String::from_utf8_lossy(x)
                    .parse::<usize>()
                    .map_err(|_| "number".to_owned())
            };
            let w = n(tok()?)?;
            let h = n(tok()?)?;
            if tok()? != b"255" {
                return Err("maxval".into());
            }
            i += 1;
            let t = Instant::now();
            let y = p.recognize_rows(b[i..].chunks_exact(w), w, h, 1, &dict, 100_000)?;
            println!("REC {:.6}s {}\t{}", t.elapsed().as_secs_f64(), truth, y);
        }
    }
    Ok(())
}
