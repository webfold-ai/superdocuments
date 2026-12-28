// Pinned Paddle PIR SVTR Gujarati: byte-exact parameter admission, then native stem Conv only.
// No checkpoint conversion; no full graph or OCR inference claim.
use apeiron::{crypto::sha256::sha256, learn::solve::gemm::gemm_nt};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    time::Instant,
};
use wirefold::codec::syntax::{Atom, Surface, SyntaxTerm as T, parse_surface};
type R<A> = Result<A, String>;
fn hex(b: &[u8]) -> String {
    sha256(b).iter().map(|v| format!("{v:02x}")).collect()
}
fn f<'a>(t: &'a T, k: &str) -> R<&'a T> {
    let T::Bu(d) = t else {
        return Err("object".into());
    };
    d.iter()
        .find(|(s, _)| s == k)
        .map(|(_, v)| v)
        .ok_or_else(|| format!("missing {k}"))
}
fn a(t: &T) -> R<&[T]> {
    if let T::Fourth(x) = t {
        Ok(x)
    } else {
        Err("array".into())
    }
}
fn s(t: &T) -> R<&str> {
    if let T::B(Atom::Str(x)) = t {
        Ok(x)
    } else {
        Err("string".into())
    }
}
fn n(t: &T) -> R<i64> {
    if let T::B(Atom::Num(x)) = t {
        x.parse().map_err(|_| "integer".into())
    } else {
        Err("integer".into())
    }
}
fn get<'a>(t: &'a T, k: usize) -> R<&'a T> {
    a(t)?.get(k).ok_or("index".into())
}
fn dims(t: &T) -> R<Vec<usize>> {
    a(t)?
        .iter()
        .map(|x| usize::try_from(n(x)?).map_err(|_| "dimension".into()))
        .collect()
}
fn take<'a>(b: &'a [u8], i: &mut usize, n: usize) -> R<&'a [u8]> {
    let j = i.checked_add(n).ok_or("offset")?;
    let s = b.get(*i..j).ok_or("short")?;
    *i = j;
    Ok(s)
}
fn u32v(b: &[u8], i: &mut usize) -> R<u32> {
    Ok(u32::from_le_bytes(take(b, i, 4)?.try_into().unwrap()))
}
fn u64v(b: &[u8], i: &mut usize) -> R<u64> {
    Ok(u64::from_le_bytes(take(b, i, 8)?.try_into().unwrap()))
}
fn var(b: &[u8], i: &mut usize) -> R<u64> {
    let mut v = 0;
    for j in 0..10 {
        let c = *take(b, i, 1)?.first().unwrap();
        if j == 9 && c > 1 {
            return Err("varint overflow".into());
        }
        v |= (u64::from(c & 127)) << (7 * j);
        if c < 128 {
            return Ok(v);
        }
    }
    Err("varint".into())
}
fn desc(b: &[u8]) -> R<Vec<usize>> {
    let mut i = 0;
    let mut ty = None;
    let mut d = vec![];
    while i < b.len() {
        let key = var(b, &mut i)?;
        match key {
            8 => {
                if ty.replace(var(b, &mut i)?).is_some() {
                    return Err("duplicate type".into());
                }
            }
            16 => d.push(usize::try_from(var(b, &mut i)?).map_err(|_| "dimension")?),
            18 => {
                let z = usize::try_from(var(b, &mut i)?).map_err(|_| "length")?;
                let c = take(b, &mut i, z)?;
                let mut j = 0;
                while j < c.len() {
                    d.push(usize::try_from(var(c, &mut j)?).map_err(|_| "dimension")?)
                }
            }
            _ => return Err(format!("unexpected TensorDesc field {key}")),
        }
    }
    if ty != Some(5) || d.len() > 8 || d.iter().any(|&v| v == 0 || v > 1_000_000) {
        return Err("descriptor".into());
    }
    Ok(d)
}
struct Param<'a> {
    id: i64,
    d: Vec<usize>,
    name: &'a str,
}
fn params<'a>(graph: &'a T) -> R<(Vec<Param<'a>>, BTreeMap<String, usize>)> {
    let program = f(graph, "program")?;
    let regions = a(f(program, "regions")?)?;
    if regions.len() != 1 {
        return Err("regions".into());
    }
    let blocks = a(f(&regions[0], "blocks")?)?;
    if blocks.len() != 1 {
        return Err("blocks".into());
    }
    let ops = a(f(&blocks[0], "ops")?)?;
    let mut p = vec![];
    let mut seen = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut inventory = BTreeMap::new();
    for o in ops {
        let kind = s(f(o, "#")?)?;
        *inventory.entry(kind.to_owned()).or_insert(0) += 1;
        if kind == "p" {
            let attrs = f(o, "A")?;
            let name = s(get(attrs, 3)?)?;
            if !seen.insert(name) {
                return Err("duplicate param".into());
            }
            let out = f(o, "O")?;
            let id = n(f(out, "%")?)?;
            if !ids.insert(id) {
                return Err("duplicate id".into());
            }
            let shape = f(f(out, "TT")?, "D")?;
            if s(f(get(shape, 0)?, "#")?)? != "0.t_f32" {
                return Err("non-f32".into());
            }
            if n(get(f(o, "OA")?, 0)?)? != 1 {
                return Err("not persistable".into());
            }
            p.push(Param {
                id,
                d: dims(get(shape, 1)?)?,
                name,
            });
        }
    }
    p.sort_by_key(|x| x.name);
    Ok((p, inventory))
}
fn read_params<'a>(file: &'a [u8], p: &[Param<'_>]) -> R<BTreeMap<i64, &'a [u8]>> {
    let mut i = 0;
    let mut out = BTreeMap::new();
    for param in p {
        if u32v(file, &mut i)? != 0 || u64v(file, &mut i)? != 0 || u32v(file, &mut i)? != 0 {
            return Err("version/LoD".into());
        }
        let h = u32v(file, &mut i)? as usize;
        if h == 0 || h > 128 {
            return Err("descriptor size".into());
        }
        let d = desc(take(file, &mut i, h)?)?;
        if d != param.d {
            return Err(format!(
                "{} descriptor mismatch {:?} != {:?}",
                param.name, d, param.d
            ));
        }
        let len = d
            .iter()
            .try_fold(4usize, |a, &v| a.checked_mul(v))
            .ok_or("extent")?;
        let raw = take(file, &mut i, len)?;
        if raw
            .chunks_exact(4)
            .any(|b| !f32::from_le_bytes(b.try_into().unwrap()).is_finite())
        {
            return Err(format!("nonfinite {}", param.name));
        }
        out.insert(param.id, raw);
    }
    if i != file.len() {
        return Err(format!("trailing bytes {} vs {}", i, file.len()));
    }
    Ok(out)
}
fn pgm(raw: &[u8]) -> R<(usize, usize, &[u8])> {
    let mut i = 0;
    let mut token = || -> R<&[u8]> {
        while raw.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
            i += 1
        }
        let a = i;
        while raw.get(i).is_some_and(|b| !b.is_ascii_whitespace()) {
            i += 1
        }
        raw.get(a..i).ok_or("header".into())
    };
    if token()? != b"P5" {
        return Err("P5".into());
    }
    let parse = |a: &[u8]| {
        std::str::from_utf8(a)
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or("size")
    };
    let w = parse(token()?)?;
    let h = parse(token()?)?;
    if token()? != b"255" || raw.get(i) != Some(&b'\n') || w == 0 || h == 0 {
        return Err("PGM".into());
    }
    i += 1;
    if w.checked_mul(h) != Some(raw.len() - i) {
        return Err("extent".into());
    }
    Ok((w, h, &raw[i..]))
}
fn prep(w: usize, h: usize, p: &[u8]) -> Vec<f32> {
    let rw = ((48 * w + h - 1) / h).clamp(1, 384);
    let mut out = vec![0f32; 3 * 48 * 384];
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
            let v = (1. - fy) * ((1. - fx) * p[y0 * w + x0] as f64 + fx * p[y0 * w + x1] as f64)
                + fy * ((1. - fx) * p[y1 * w + x0] as f64 + fx * p[y1 * w + x1] as f64);
            for c in 0..3 {
                out[(c * 48 + y) * 384 + x] = (v.round() / 127.5 - 1.) as f32;
            }
        }
    }
    out
}
fn scalar(x: &[f32], w: &[f32]) -> Vec<f64> {
    let mut out = vec![0.; 24 * 192 * 16];
    for y in 0usize..24 {
        for z in 0usize..192 {
            for o in 0..16 {
                let mut v = 0.;
                for c in 0..3 {
                    for dy in 0..3 {
                        let yy = (2 * y + dy).checked_sub(1);
                        for dx in 0..3 {
                            let xx = (2 * z + dx).checked_sub(1);
                            if let (Some(yy), Some(xx)) = (yy, xx) {
                                if yy < 48 && xx < 384 {
                                    v += f64::from(x[(c * 48 + yy) * 384 + xx])
                                        * f64::from(w[((o * 3 + c) * 3 + dy) * 3 + dx])
                                }
                            }
                        }
                    }
                }
                out[(y * 192 + z) * 16 + o] = v
            }
        }
    }
    out
}
fn compiled(x: &[f32], w: &[f32]) -> R<Vec<f64>> {
    // Same pinned Apeiron exact Q32.32 GEMM used by root Native PP-OCR det lane.
    let q = |v: f32| ((v as f64) * 4294967296.).round() as i64;
    let x = x.iter().copied().map(q).collect::<Vec<_>>();
    let weights = w.iter().copied().map(q).collect::<Vec<_>>();
    let mut panel = vec![0i64; 24 * 192 * 27];
    for y in 0usize..24 {
        for z in 0usize..192 {
            let row = &mut panel[(y * 192 + z) * 27..(y * 192 + z + 1) * 27];
            let mut k = 0;
            for c in 0..3 {
                for dy in 0..3 {
                    let yy = (2 * y + dy).wrapping_sub(1);
                    for dx in 0..3 {
                        let xx = (2 * z + dx).wrapping_sub(1);
                        if yy < 48 && xx < 384 {
                            row[k] = x[(c * 48 + yy) * 384 + xx]
                        }
                        k += 1
                    }
                }
            }
        }
    }
    let out = gemm_nt(&panel, &weights, 24 * 192, 27, 16).map_err(|e| format!("{e:?}"))?;
    Ok(out.iter().map(|&v| v as f64 / 4294967296.).collect())
}
fn main() -> R<()> {
    let x = fs::read("guj/inference.json").map_err(|e| e.to_string())?;
    let p = fs::read("guj/inference.pdiparams").map_err(|e| e.to_string())?;
    if hex(&x) != "4efd3eb0dc002eff604249f52a0b9b3f537693484157a6143d45bd472b6d1eee"
        || hex(&p) != "5372a0609559497adb24b2f5eef3f356c3077c7fab33034eec5b2b6b8a8ee4f7"
    {
        return Err("pin".into());
    }
    let graph = parse_surface(
        Surface::Json,
        std::str::from_utf8(&x).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("{e:?}"))?;
    let (params, ops) = params(&graph)?;
    let loaded = read_params(&p, &params)?;
    println!(
        "params={} f32_values={} bytes={} op_types={} ops_total={}",
        loaded.len(),
        loaded.values().map(|v| v.len() / 4).sum::<usize>(),
        p.len(),
        ops.len(),
        ops.values().sum::<usize>()
    );
    for (op, n) in ops {
        println!("op {op} {n}")
    }
    let name = params.iter().find(|v| v.id == 196).ok_or("stem")?;
    if name.name != "conv2d_0.w_0" || name.d != vec![16, 3, 3, 3] {
        return Err("stem identity".into());
    }
    let weight = loaded[&196]
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect::<Vec<_>>();
    println!("stem weight sha {} dims {:?}", hex(loaded[&196]), name.d);
    let files = fs::read_to_string("corpus/gujarati-manifest.tsv").map_err(|e| e.to_string())?;
    let mut worst = 0f64;
    for line in files.lines().take(6) {
        let (path, _) = line.split_once('\t').ok_or("manifest")?;
        let raw = fs::read(path).map_err(|e| e.to_string())?;
        let (w, h, p) = pgm(&raw)?;
        let x = prep(w, h, p);
        let t = Instant::now();
        let a = scalar(&x, &weight);
        let sa = t.elapsed().as_secs_f64();
        let t = Instant::now();
        let b = compiled(&x, &weight)?;
        let sb = t.elapsed().as_secs_f64();
        if a.len() != b.len() {
            return Err("shape".into());
        }
        let delta = a
            .iter()
            .zip(b)
            .map(|(a, b)| (a - b).abs())
            .fold(0., f64::max);
        if delta > 1e-5 {
            return Err(format!("delta {delta}"));
        }
        worst = worst.max(delta);
        println!(
            "{path} output={} max_abs={delta:.9} scalar_ms={:.3} compiled_ms={:.3}",
            a.len(),
            1000. * sa,
            1000. * sb
        );
    }
    println!("worst_abs={worst:.9}");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn descriptors() {
        assert_eq!(desc(&[8, 5, 16, 64]).unwrap(), vec![64]);
        assert_eq!(
            desc(&[8, 5, 18, 4, 16, 3, 3, 3]).unwrap(),
            vec![16, 3, 3, 3]
        );
        assert!(desc(&[8, 5, 8, 5, 16, 64]).is_err());
        assert!(desc(&[8, 5, 16, 0]).is_err())
    }
    #[test]
    fn invalid_record() {
        let p = [Param {
            id: 1,
            d: vec![2],
            name: "x",
        }];
        assert!(read_params(&[0; 20], &p).is_err());
        let mut raw = vec![0; 16];
        raw.extend_from_slice(&4u32.to_le_bytes());
        raw.extend([8, 5, 16, 2]);
        raw.extend(1f32.to_le_bytes());
        raw.extend(2f32.to_le_bytes());
        assert_eq!(read_params(&raw, &p).unwrap()[&1].len(), 8);
        assert!(read_params(&raw[..raw.len() - 1], &p).is_err());
        raw.push(0);
        assert!(read_params(&raw, &p).is_err())
    }
}
