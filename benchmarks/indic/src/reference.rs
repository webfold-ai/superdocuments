mod conv_integer;
// Native Rust OCR reference: pinned official model graph, ORT only as independent backend.
use apeiron::crypto::sha256::sha256;
use ort::{session::Session, value::Tensor};
use std::{fs, time::Instant};
use unicode_normalization::UnicodeNormalization;
use wirefold::codec::syntax::{Atom, Surface, SyntaxTerm as T, parse_surface};
type R<A> = Result<A, String>;
const BEN: &str = "79b642540b5da74a0ac39317363162976df8af7785beb37677c0ebf6fdab5457";
const BENG_GLYPH: &str = "843716befc08ac94d42567f349dfdb17d63b9c60f98da1753c65d37510ade608";
const BEN_META: &str = "6190edcddd4155180e3b81731b852613d85da16e53eebe8f7208a6d73a2a1ff6";
const GUJ: &str = "829e7057df24c7f96d493bd4a383df998ebc0029ee1706bf0799bab535445376";
const PUN: &str = "de0f824de1f2b9aa3c1d67978b960615e6f47d46c749a5e97cb888fdce724b1b";
const ODI: &str = "3079e88d2f4e1b2589ccf71820b0bea4c2f051c5ca1b4e3194f903fa4985d799";
fn digest(a: &[u8]) -> String {
    sha256(a).iter().map(|x| format!("{x:02x}")).collect()
}
fn pgm(bytes: &[u8]) -> R<(usize, usize, &[u8])> {
    let mut pos = 0;
    let mut next = || -> R<&[u8]> {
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
fn field<'a>(term: &'a T, k: &str) -> R<&'a T> {
    if let T::Bu(f) = term {
        f.iter()
            .find(|(s, _)| s == k)
            .map(|(_, v)| v)
            .ok_or_else(|| format!("missing {k}"))
    } else {
        Err("metadata object".into())
    }
}
fn strings(term: &T) -> R<Vec<String>> {
    let T::Fourth(a) = term else {
        return Err("labels array".into());
    };
    a.iter()
        .map(|x| {
            if let T::B(Atom::Str(s)) = x {
                Ok(s.clone())
            } else {
                Err("label string".into())
            }
        })
        .collect()
}
fn num(x: &T) -> R<usize> {
    if let T::B(Atom::Num(n)) = x {
        n.parse().map_err(|_| "numeric".into())
    } else {
        Err("numeric".into())
    }
}
fn labels_json(raw: &str, key: &str) -> R<Vec<String>> {
    strings(field(
        &parse_surface(Surface::Json, raw).map_err(|e| format!("{e:?}"))?,
        key,
    )?)
}
fn norm_ben(s: &str) -> String {
    let s = s
        .nfc()
        .collect::<String>()
        .replace("ড\u{09bc}", "ড়")
        .replace("ঢ\u{09bc}", "ঢ়")
        .replace("য\u{09bc}", "য়");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn join_gujarati(s: &str, next: &str) -> Option<(usize, &'static str)> {
    let last = s.chars().last()?;
    let n = last.len_utf8();
    let r = match (last, next) {
        ('ે', "ા") => "ો",
        ('ૈ', "ા") => "ૌ",
        ('અ', "ા") => "આ",
        ('આ', "ે") => "ઓ",
        ('આ', "ૈ") => "ઔ",
        _ => return None,
    };
    Some((n, r))
}
fn bilinear(w: usize, h: usize, p: &[u8], ow: usize, oh: usize) -> Vec<f32> {
    // Shobdo author's pixel-center bilinear floats with clamped indices; no integer rounding.
    let mut out = vec![0.; 3 * ow * oh];
    for y in 0..oh {
        let sy = (y as f64 + 0.5) * h as f64 / oh as f64 - 0.5;
        let y0 = (sy.floor() as isize).clamp(0, h as isize - 1) as usize;
        let y1 = (y0 + 1).min(h - 1);
        let fy = (sy - y0 as f64).clamp(0., 1.);
        for x in 0..ow {
            let sx = (x as f64 + 0.5) * w as f64 / ow as f64 - 0.5;
            let x0 = (sx.floor() as isize).clamp(0, w as isize - 1) as usize;
            let x1 = (x0 + 1).min(w - 1);
            let fx = (sx - x0 as f64).clamp(0., 1.);
            let v = p[y0 * w + x0] as f64 * (1. - fx) * (1. - fy)
                + p[y0 * w + x1] as f64 * fx * (1. - fy)
                + p[y1 * w + x0] as f64 * (1. - fx) * fy
                + p[y1 * w + x1] as f64 * fx * fy;
            for c in 0..3 {
                out[c * ow * oh + y * ow + x] = ((v / 255. - 0.5) / 0.5) as f32
            }
        }
    }
    out
}
fn kernel(x: f64, cubic: bool) -> f64 {
    let x = x.abs();
    if !cubic {
        (1. - x).max(0.)
    } else if x < 1. {
        1.5 * x * x * x - 2.5 * x * x + 1.
    } else if x < 2. {
        -0.5 * x * x * x + 2.5 * x * x - 4. * x + 2.
    } else {
        0.
    }
}
fn weights(src: usize, dst: usize, k: usize, cubic: bool) -> Vec<(usize, f64)> {
    let scale = src as f64 / dst as f64;
    let sigma = scale.max(1.);
    let center = (k as f64 + 0.5) * scale - 0.5;
    let support = if cubic { 2. } else { 1. };
    let lo = ((center - support * sigma).floor() as isize).max(0) as usize;
    let hi = ((center + support * sigma).ceil() as isize).min(src as isize - 1) as usize;
    let mut a = (lo..=hi)
        .map(|i| (i, kernel((i as f64 - center) / sigma, cubic)))
        .collect::<Vec<_>>();
    let sum = a.iter().map(|v| v.1).sum::<f64>();
    for v in &mut a {
        v.1 /= sum
    }
    a
}
fn pillow_ref(w: usize, h: usize, p: &[u8], ow: usize, oh: usize, cubic: bool) -> Vec<f32> {
    // Independent separable antialiasing triangle/Catmull-Rom reference, u8 round
    // between passes. Vendor PIL rounding is not claimed bit-identical.
    let mut tmp = vec![0.; h * ow];
    for x in 0..ow {
        let a = weights(w, ow, x, cubic);
        for y in 0..h {
            tmp[y * ow + x] = a
                .iter()
                .map(|&(sx, wx)| wx * p[y * w + sx] as f64)
                .sum::<f64>()
                .round()
                .clamp(0., 255.)
        }
    }
    let mut out = vec![0.; 3 * ow * oh];
    for y in 0..oh {
        let a = weights(h, oh, y, cubic);
        for x in 0..ow {
            let v = a
                .iter()
                .map(|&(sy, wy)| wy * tmp[sy * ow + x])
                .sum::<f64>()
                .round()
                .clamp(0., 255.);
            for c in 0..3 {
                out[c * ow * oh + y * ow + x] = ((v / 255. - 0.5) / 0.5) as f32
            }
        }
    }
    out
}
fn best(row: &[f32]) -> R<usize> {
    let mut top = (f32::NEG_INFINITY, 0usize);
    for (i, &v) in row.iter().enumerate() {
        if !v.is_finite() {
            return Err("nonfinite".into());
        }
        if v > top.0 {
            top = (v, i)
        }
    }
    Ok(top.1)
}
fn decode(raw: &[f32], n: usize, labels: &[String], mode: &str, eos: usize) -> R<String> {
    if n < 2
        || (n != labels.len() && !(mode == "odia" && n + 2 == labels.len()))
        || raw.len() % n != 0
    {
        return Err(format!("class shape {n} != {}", labels.len()));
    }
    let mut s = String::new();
    let mut prev = 0;
    for row in raw.chunks_exact(n) {
        let i = best(row)?;
        if mode == "odia" {
            if i == eos {
                break;
            }
            let t = &labels[i];
            if t.starts_with('<') && t.ends_with('>') {
                return Err("unexpected PARSeq control".into());
            }
            s.push_str(t)
        } else if i != 0 && i != prev {
            let t = &labels[i];
            if mode == "bengali" {
                if !(t.starts_with('<') && t.ends_with('>')) {
                    s.push_str(t)
                }
            } else if mode == "gujarati" {
                if let Some((n, t)) = join_gujarati(&s, t) {
                    s.truncate(s.len() - n);
                    s.push_str(t)
                } else {
                    s.push_str(t)
                }
            } else {
                s.push_str(t)
            }
        }
        prev = i;
    }
    if mode == "bengali" {
        s = norm_ben(&s)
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
            e[j + 1] = (e[j] + 1).min(d[j + 1] + 1).min(d[j] + usize::from(c != y))
        }
        d = e
    }
    d[b.len()]
}
fn input(
    mode: &str,
    w: usize,
    h: usize,
    p: &[u8],
    oh: usize,
    ow_fixed: usize,
) -> (usize, Vec<f32>) {
    let ow = if mode == "bengali" {
        ((48. * w as f64 / h as f64).round_ties_even() as usize).clamp(8, 640)
    } else if mode == "odia" {
        ow_fixed
    } else {
        ((48 * w + h - 1) / h).clamp(8, 3200)
    };
    let data = if mode == "bengali" {
        bilinear(w, h, p, ow, oh)
    } else {
        pillow_ref(w, h, p, ow, oh, mode == "odia")
    };
    (ow, data)
}
fn columns(w: usize, h: usize, p: &[u8]) -> Vec<usize> {
    let n = (w * h) as f64;
    let m = p.iter().map(|&x| f64::from(x)).sum::<f64>() / n;
    let dev = (p.iter().map(|&x| (f64::from(x) - m).powi(2)).sum::<f64>() / n).sqrt();
    let thresh = m - 0.5 * dev;
    let mut c = vec![0; w];
    for row in p.chunks_exact(w) {
        for (x, &v) in row.iter().enumerate() {
            if f64::from(v) < thresh {
                c[x] += 1
            }
        }
    }
    c
}
fn word_ranges(w: usize, h: usize, p: &[u8]) -> Vec<(usize, usize)> {
    let ink = columns(w, h, p);
    let gap = (3 * h / 10).max(3);
    let mut out = vec![];
    let mut start = None;
    let mut blank = 0;
    for (x, &v) in ink.iter().enumerate() {
        if v > 0 {
            if start.is_none() {
                start = Some(x)
            }
            blank = 0
        } else if let Some(a) = start {
            blank += 1;
            if blank >= gap {
                let b = x - blank + 1;
                if b - a > 2 {
                    out.push((a, b))
                }
                start = None;
                blank = 0
            }
        }
    }
    if let Some(a) = start {
        if w - a > 2 {
            out.push((a, w))
        }
    }
    out
}
fn crop(w: usize, p: &[u8], a: usize, b: usize) -> Vec<u8> {
    p.chunks_exact(w)
        .flat_map(|row| row[a..b].iter().copied())
        .collect()
}
fn split_long(w: usize, h: usize, p: &[u8], a: usize, b: usize) -> Vec<(usize, usize)> {
    let width = b - a;
    if width <= 4 * h {
        return vec![(a, b)];
    }
    let local = crop(w, p, a, b);
    let ink = columns(width, h, &local);
    let n = width.div_ceil(4 * h);
    let mut cuts = vec![0];
    for k in 1..n {
        let target = k * width / n;
        let lo = (cuts.last().unwrap() + h / 2).max(target.saturating_sub(h / 2));
        let hi = (width - h / 2).min(target + h / 2);
        if hi > lo {
            let best = (lo..hi).min_by_key(|&i| ink[i]).unwrap();
            cuts.push(best)
        }
    }
    cuts.push(width);
    cuts.windows(2)
        .filter_map(|q| (q[1] - q[0] > 2).then_some((a + q[0], a + q[1])))
        .collect()
}
fn run_odia_line(
    ses: &Session,
    w: usize,
    h: usize,
    p: &[u8],
    labels: &[String],
    eos: usize,
) -> Result<(String, usize, f64, f64), Box<dyn std::error::Error>> {
    let mut out = String::new();
    let mut pieces_n = 0;
    let (mut prep, mut inf) = (0., 0.);
    let pad = (h / 8).max(2);
    for (a, b) in word_ranges(w, h, p) {
        if !out.is_empty() {
            out.push(' ')
        }
        for (l, r) in split_long(w, h, p, a, b) {
            let start = Instant::now();
            let x0 = l.saturating_sub(pad);
            let x1 = (r + pad).min(w);
            let data = crop(w, p, x0, x1);
            let (_, x) = input("odia", x1 - x0, h, &data, 32, 128);
            prep += start.elapsed().as_secs_f64();
            let start = Instant::now();
            let outputs = ses.run(ort::inputs![Tensor::from_array((
                [1usize, 3, 32, 128],
                x
            ))?]?)?;
            inf += start.elapsed().as_secs_f64();
            let (shape, v) = outputs[0].try_extract_raw_tensor::<f32>()?;
            if shape.len() != 3 || shape[0] != 1 {
                return Err(format!("shape {shape:?}").into());
            }
            out.push_str(&decode(v, shape[2] as usize, labels, "odia", eos)?);
            pieces_n += 1;
        }
    }
    Ok((out, pieces_n, prep, inf))
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a = std::env::args().collect::<Vec<_>>();
    if a.len() != 5 {
        return Err("mode model metadata-or-dash manifest".into());
    }
    let line_mode = a[1] == "odia-line";
    let mode = if line_mode { "odia" } else { a[1].as_str() };
    let expected = match mode {
        "bengali" => BEN,
        "bengali-glyphly" => BENG_GLYPH,
        "gujarati" => GUJ,
        "punjabi" => PUN,
        "odia" => ODI,
        _ => return Err("mode".into()),
    };
    let raw = fs::read(&a[2])?;
    if digest(&raw) != expected {
        return Err("model hash".into());
    }
    let dylib = std::env::var("ORT_DYLIB_PATH")
        .unwrap_or_else(|_| "/usr/lib/x86_64-linux-gnu/libonnxruntime.so.1.21".to_owned());
    ort::init_from(dylib).commit()?;
    let mut builder = Session::builder()?.with_intra_threads(2)?;
    if mode == "odia" {
        builder = builder.with_operators(conv_integer::domain()?)?;
    }
    let ses = builder.commit_from_memory(&raw)?; // execute the exact bytes that passed the SHA gate.
    let (labels, oh, ow, eos) = if mode == "bengali" {
        let raw = fs::read(&a[3])?;
        if digest(&raw) != BEN_META {
            return Err("metadata hash".into());
        }
        let labels = labels_json(std::str::from_utf8(&raw)?, "symbols")?;
        if labels.len() != 188 || labels[0] != "<blank>" {
            return Err("Bengali vocabulary".into());
        }
        (labels, 48, 640, 0)
    } else if mode == "odia" {
        let raw = ses
            .metadata()?
            .custom("glyphly")?
            .ok_or("glyphly metadata")?;
        eprintln!("glyphly-meta {raw}");
        let term = parse_surface(Surface::Json, &raw).map_err(|e| format!("{e:?}"))?;
        let labels = strings(field(&term, "itos")?)?;
        let eos = num(field(&term, "eos")?)?;
        let T::Fourth(d) = field(&term, "img_size")? else {
            return Err("img_size".into());
        };
        if d.len() != 2 {
            return Err("size rank".into());
        }
        let h = num(&d[0])?;
        let w = num(&d[1])?;
        if eos >= labels.len() || h != 32 || w != 128 {
            return Err("unexpected Odia metadata".into());
        }
        (labels, h, w, eos)
    } else {
        let raw = ses
            .metadata()?
            .custom("character")?
            .ok_or("character metadata")?;
        let mut labels = vec![String::new()];
        labels.extend(raw.lines().map(str::to_owned));
        labels.push(" ".into());
        (labels, 48, 3200, 0)
    };
    eprintln!(
        "model_sha={expected} labels={} label_sha={} eos={eos} inputs={:?} outputs={:?}",
        labels.len(),
        digest(labels.join("\n").as_bytes()),
        ses.inputs,
        ses.outputs
    );
    let mut total = 0;
    let mut nfc_chars = 0;
    let mut errors = 0;
    let mut outside = 0;
    let mut norm_errors = 0;
    let (mut ms, mut prep) = (0., 0.);
    let mut n = 0;
    for line in fs::read_to_string(&a[4])?.lines() {
        let (path, truth) = line.split_once('\t').ok_or("manifest")?;
        total += truth.chars().count();
        nfc_chars += truth.nfc().count();
        outside += truth
            .chars()
            .filter(|&c| !labels.iter().any(|t| t.contains(c)))
            .count();
        let pixels = fs::read(path)?;
        let (w, h, p) = pgm(&pixels)?;
        if line_mode {
            let (out, pieces, pr, inf) = run_odia_line(&ses, w, h, p, &labels, eos)?;
            prep += pr;
            ms += inf;
            n += 1;
            let ed = edit(truth, &out);
            errors += ed;
            norm_errors += edit(
                &truth.nfc().collect::<String>(),
                &out.nfc().collect::<String>(),
            );
            println!("{path}\t{truth}\t{out}\t{ed}\tpieces={pieces}");
            continue;
        }
        let start = Instant::now();
        let (ww, x) = input(mode, w, h, p, oh, ow);
        prep += start.elapsed().as_secs_f64();
        let t = Instant::now();
        let outputs = ses.run(ort::inputs![Tensor::from_array(([1usize, 3, oh, ww], x))?]?)?;
        ms += t.elapsed().as_secs_f64();
        let (shape, v) = outputs[0].try_extract_raw_tensor::<f32>()?;
        if shape.len() != 3 || shape[0] != 1 {
            return Err(format!("shape {shape:?}").into());
        }
        let out = decode(v, shape[2] as usize, &labels, mode, eos)?;
        let edits = edit(truth, &out);
        errors += edits;
        norm_errors += edit(
            &truth.nfc().collect::<String>(),
            &out.nfc().collect::<String>(),
        );
        n += 1;
        println!("{path}\t{truth}\t{out}\t{edits}\t{:?}", shape);
    }
    println!(
        "lines={n} chars={total} edits={errors} nfc_chars={nfc_chars} nfc_edits={norm_errors} outside_vocab={outside} prep_sec={prep:.6} inference_sec={ms:.6}"
    );
    if let Ok(s) = fs::read_to_string("/proc/self/status") {
        if let Some(v) = s.lines().find(|l| l.starts_with("VmHWM:")) {
            println!("{v}")
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parser() {
        assert_eq!(pgm(b"P5\n2 1\n255\n\xff\x00").unwrap().2, &[255, 0]);
        assert!(pgm(b"P5\n2 1\n255\n\xff").is_err())
    }
    #[test]
    fn resize() {
        let (w, a) = input("bengali", 2, 2, &[255; 4], 48, 640);
        assert_eq!(w, 48);
        assert!(a.iter().all(|v| *v == 1.));
        let (w, a) = input("odia", 2, 2, &[0; 4], 32, 128);
        assert_eq!(w, 128);
        assert!(a.iter().all(|v| *v == -1.))
    }
    #[test]
    fn ctc_shape() {
        let l = vec!["".into(), "ক".into(), "খ".into()];
        let x = [0., 1., 0., 0., 1., 0., 1., 0., 0., 0., 1., 0.];
        assert_eq!(decode(&x, 3, &l, "bengali", 0).unwrap(), "কক");
        assert!(decode(&x, 4, &l, "bengali", 0).is_err());
        assert!(decode(&[f32::NAN, 1., 0.], 3, &l, "bengali", 0).is_err())
    }
    #[test]
    fn unicode_and_gujarati() {
        assert_eq!(norm_ben(" ড\u{09bc}  য় "), "ড় য়");
        let l = vec!["".into(), "ે".into(), "ા".into()];
        assert_eq!(
            decode(&[0., 1., 0., 0., 0., 1.], 3, &l, "gujarati", 0).unwrap(),
            "ો"
        )
    }
    #[test]
    fn line_split() {
        let mut p = vec![255u8; 20 * 10];
        for y in 2..8 {
            for x in [1, 2, 3, 11, 12, 13] {
                p[y * 20 + x] = 0
            }
        }
        assert_eq!(word_ranges(20, 10, &p), vec![(1, 4), (11, 14)]);
        assert_eq!(split_long(20, 10, &p, 1, 14), vec![(1, 14)])
    }
    #[test]
    fn parseq_no_ctc_or_repeat() {
        let l = vec!["<eos>".into(), "ଅ".into(), "ଆ".into()];
        assert_eq!(
            decode(
                &[0., 1., 0., 0., 1., 0., 1., 0., 0., 0., 0., 1.],
                3,
                &l,
                "odia",
                0
            )
            .unwrap(),
            "ଅଅ"
        )
    }
}
