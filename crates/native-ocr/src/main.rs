mod runtime;
use apeiron::crypto::sha256::sha256;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::Instant,
};
use wirefold::codec::{
    proto_cursor::{Cursor, Field, PackedVarints, Value},
    syntax::{cerealize_term, decerealize_term, Atom, SyntaxTerm},
};
type Res<T> = Result<T, String>;
fn hex(x: [u8; 32]) -> String {
    x.iter().map(|v| format!("{v:02x}")).collect()
}
fn fields(b: &[u8]) -> Res<Vec<Field<'_>>> {
    let mut c = Cursor::new(b, 200_000);
    let mut out = Vec::new();
    while let Some(f) = c.next_field().map_err(|e| e.to_string())? {
        out.push(f)
    }
    Ok(out)
}
fn bytes(v: Value<'_>) -> Res<&[u8]> {
    if let Value::Bytes(x) = v {
        Ok(x)
    } else {
        Err("wrong wire bytes".into())
    }
}
fn text(v: Value<'_>) -> Res<&str> {
    std::str::from_utf8(bytes(v)?).map_err(|_| "invalid utf8".into())
}
fn integer(v: Value<'_>) -> Res<u64> {
    if let Value::Varint(x) = v {
        Ok(x)
    } else {
        Err("wrong wire varint".into())
    }
}
fn fixed32(v: Value<'_>) -> Res<f32> {
    if let Value::Fixed32(x) = v {
        Ok(f32::from_le_bytes(x.try_into().unwrap()))
    } else {
        Err("wrong wire fixed32".into())
    }
}
fn one<'a>(f: &[Field<'a>], n: u32) -> Res<Option<Value<'a>>> {
    let mut it = f.iter().filter(|x| x.number == n);
    let out = it.next().map(|x| x.value);
    if it.next().is_some() {
        Err(format!("duplicate singular field {n}"))
    } else {
        Ok(out)
    }
}
fn required<'a>(f: &[Field<'a>], n: u32) -> Res<Value<'a>> {
    one(f, n)?.ok_or_else(|| format!("missing required {n}"))
}
fn repeat<'a, 'f>(f: &'f [Field<'a>], n: u32) -> impl Iterator<Item = Value<'a>> + 'f {
    f.iter().filter(move |x| x.number == n).map(|x| x.value)
}
fn ints(f: &[Field<'_>], n: u32) -> Res<Vec<i64>> {
    let mut a = Vec::new();
    for v in repeat(f, n) {
        match v {
            Value::Varint(x) => a.push(x as i64),
            Value::Bytes(b) => {
                let mut p = PackedVarints::new(b, 1_000_000);
                while let Some(x) = p.next_value().map_err(|e| e.to_string())? {
                    a.push(x as i64)
                }
            }
            _ => return Err("bad packed integer".into()),
        }
    }
    Ok(a)
}
#[derive(Debug)]
struct Tensor<'a> {
    name: &'a str,
    dims: Vec<i64>,
    ty: u64,
    raw: &'a [u8],
    count: usize,
}
impl<'a> Tensor<'a> {
    fn parse(b: &'a [u8], require_name: bool) -> Res<Self> {
        let f = fields(b)?;
        let name = one(&f, 8)?.map(text).transpose()?.unwrap_or("");
        if require_name && name.is_empty() {
            return Err("unnamed initializer".into());
        }
        let dims = ints(&f, 1)?;
        if dims.len() > 16 || dims.iter().any(|&n| n < 0 || n > 10_000_000) {
            return Err("tensor extent".into());
        }
        let count = dims
            .iter()
            .try_fold(1usize, |acc, &n| acc.checked_mul(n as usize))
            .ok_or("tensor multiplication")?;
        let ty = integer(required(&f, 2)?)?;
        let width = match ty {
            1 => 4,
            7 => 8,
            6 => 4,
            9 => 1,
            11 => 8,
            _ => return Err(format!("unsupported dtype {ty}")),
        };
        if one(&f, 13)?.is_some()
            || one(&f, 14)?.map(integer).transpose()?.unwrap_or(0) != 0
            || one(&f, 3)?.is_some()
        {
            return Err("external or segmented tensor".into());
        }
        // Actual checkpoint uses raw_data. Typed repeated storage is rejected, not silently ignored.
        let raw = one(&f, 9)?.map(bytes).transpose()?.unwrap_or(&[]);
        if count.checked_mul(width) != Some(raw.len())
            || f.iter()
                .any(|x| matches!(x.number, 4 | 5 | 6 | 7 | 10 | 11))
        {
            return Err(format!(
                "tensor payload {name} dims {dims:?} ty {ty} raw {}",
                raw.len()
            ));
        }
        if ty == 1
            && raw
                .chunks_exact(4)
                .any(|x| !f32::from_le_bytes(x.try_into().unwrap()).is_finite())
        {
            return Err(format!("nonfinite {name}"));
        }
        if ty == 11
            && raw
                .chunks_exact(8)
                .any(|x| !f64::from_le_bytes(x.try_into().unwrap()).is_finite())
        {
            return Err(format!("nonfinite {name}"));
        }
        Ok(Self {
            name,
            dims,
            ty,
            raw,
            count,
        })
    }
    fn f32_values(&self) -> Res<Vec<f32>> {
        if self.ty != 1 {
            return Err("not F32".into());
        }
        Ok(self
            .raw
            .chunks_exact(4)
            .map(|x| f32::from_le_bytes(x.try_into().unwrap()))
            .collect())
    }
}
#[derive(Debug)]
enum Attr<'a> {
    Int(i64),
    Ints(Vec<i64>),
    Float(f32),
    String(&'a str),
    Tensor(Tensor<'a>),
}
#[derive(Debug)]
struct Node<'a> {
    name: &'a str,
    op: &'a str,
    domain: &'a str,
    inputs: Vec<&'a str>,
    outputs: Vec<&'a str>,
    attrs: BTreeMap<&'a str, Attr<'a>>,
}
impl<'a> Node<'a> {
    fn parse(b: &'a [u8]) -> Res<Self> {
        let f = fields(b)?;
        let name = one(&f, 3)?.map(text).transpose()?.unwrap_or("");
        let op = text(required(&f, 4)?)?;
        let domain = one(&f, 7)?.map(text).transpose()?.unwrap_or("");
        if !domain.is_empty() && domain != "ai.onnx" {
            return Err(format!("foreign domain {domain}"));
        }
        let inputs = repeat(&f, 1).map(text).collect::<Res<Vec<_>>>()?;
        let outputs = repeat(&f, 2).map(text).collect::<Res<Vec<_>>>()?;
        if outputs.is_empty() || outputs.iter().all(|s| s.is_empty()) {
            return Err("empty output".into());
        }
        let mut attrs = BTreeMap::new();
        for a in repeat(&f, 5) {
            let f = fields(bytes(a)?)?;
            let n = text(required(&f, 1)?)?;
            let ty = integer(required(&f, 20)?)?;
            let v = match ty {
                1 => Attr::Float(fixed32(required(&f, 2)?)?),
                2 => Attr::Int(integer(required(&f, 3)?)? as i64),
                3 => Attr::String(text(required(&f, 4)?)?),
                4 => Attr::Tensor(Tensor::parse(bytes(required(&f, 5)?)?, false)?),
                7 => Attr::Ints(ints(&f, 8)?),
                _ => return Err(format!("unsupported attribute {n} type {ty}")),
            };
            if attrs.insert(n, v).is_some() {
                return Err("duplicate attr".into());
            }
        }
        Ok(Self {
            name,
            op,
            domain,
            inputs,
            outputs,
            attrs,
        })
    }
}
fn vi(b: &[u8]) -> Res<(&str, Vec<String>, u64)> {
    let f = fields(b)?;
    let name = text(required(&f, 1)?)?;
    let ty = fields(bytes(required(&f, 2)?)?)?;
    let ten = fields(bytes(required(&ty, 1)?)?)?;
    let elem = integer(required(&ten, 1)?)?;
    let s = fields(bytes(required(&ten, 2)?)?)?;
    let mut dims = vec![];
    for a in repeat(&s, 1) {
        let f = fields(bytes(a)?)?;
        let v = one(&f, 1)?.map(integer).transpose()?;
        let p = one(&f, 2)?.map(text).transpose()?;
        dims.push(match (v, p) {
            (Some(x), None) => x.to_string(),
            (None, Some(p)) => p.to_string(),
            (None, None) => "?".into(),
            _ => return Err("shape union".into()),
        })
    }
    Ok((name, dims, elem))
}
struct Graph<'a> {
    tensors: BTreeMap<&'a str, Tensor<'a>>,
    nodes: Vec<Node<'a>>,
    inputs: Vec<(&'a str, Vec<String>, u64)>,
    outputs: Vec<(&'a str, Vec<String>, u64)>,
    opset: u64,
    ir: u64,
}
fn graph(b: &[u8]) -> Res<Graph<'_>> {
    let f = fields(b)?;
    let ir = integer(required(&f, 1)?)?;
    let mut opset = None;
    for v in repeat(&f, 8) {
        let f = fields(bytes(v)?)?;
        let d = one(&f, 1)?.map(text).transpose()?.unwrap_or("");
        if !d.is_empty() && d != "ai.onnx" {
            return Err(format!("non standard opset {d}"));
        }
        if opset.replace(integer(required(&f, 2)?)?).is_some() {
            return Err("duplicate opset".into());
        }
    }
    if f.iter().any(|x| matches!(x.number, 20 | 25 | 26)) {
        return Err("training/custom graph".into());
    }
    let f = fields(bytes(required(&f, 7)?)?)?;
    if f.iter().any(|x| x.number == 15) {
        return Err("sparse initializer".into());
    }
    let mut tensors = BTreeMap::new();
    for v in repeat(&f, 5) {
        let t = Tensor::parse(bytes(v)?, true)?;
        if tensors.insert(t.name, t).is_some() {
            return Err("duplicate tensor".into());
        }
    }
    let inputs = repeat(&f, 11)
        .map(|x| vi(bytes(x)?))
        .collect::<Res<Vec<_>>>()?;
    let outputs = repeat(&f, 12)
        .map(|x| vi(bytes(x)?))
        .collect::<Res<Vec<_>>>()?;
    let mut known = tensors.keys().copied().collect::<BTreeSet<_>>();
    for (n, _, _) in &inputs {
        known.insert(n);
    }
    let mut nodes = vec![];
    for b in repeat(&f, 1) {
        let n = Node::parse(bytes(b)?)?;
        for &i in &n.inputs {
            if !i.is_empty() && !known.contains(i) {
                return Err(format!("unknown input {} {i}", n.name));
            }
        }
        for &o in &n.outputs {
            if !o.is_empty() && !known.insert(o) {
                return Err(format!("duplicate value {o}"));
            }
        }
        nodes.push(n)
    }
    for (n, _, _) in &outputs {
        if !known.contains(n) {
            return Err("unbound graph output".into());
        }
    }
    Ok(Graph {
        tensors,
        nodes,
        inputs,
        outputs,
        opset: opset.ok_or("opset")?,
        ir,
    })
}
fn manifest(g: &Graph, sha: &str) -> Res<Vec<u8>> {
    let st = |s: &str| SyntaxTerm::B(Atom::Str(s.to_owned()));
    let tn = g
        .tensors
        .values()
        .map(|t| {
            SyntaxTerm::Bu(vec![
                ("name".into(), st(t.name)),
                ("dtype".into(), st(&t.ty.to_string())),
                (
                    "shape".into(),
                    SyntaxTerm::Fourth(t.dims.iter().map(|s| st(&s.to_string())).collect()),
                ),
                ("raw_sha256".into(), st(&hex(sha256(t.raw)))),
            ])
        })
        .collect();
    let term = SyntaxTerm::Bu(vec![
        ("model_sha256".into(), st(sha)),
        ("ir".into(), st(&g.ir.to_string())),
        ("opset".into(), st(&g.opset.to_string())),
        ("tensors".into(), SyntaxTerm::Fourth(tn)),
        (
            "ops".into(),
            SyntaxTerm::Fourth(g.nodes.iter().map(|n| st(n.op)).collect()),
        ),
    ]);
    let w = cerealize_term(&term);
    if decerealize_term(&w).map_err(|e| format!("{e:?}"))? != term {
        return Err("Wirefold manifest mismatch".into());
    }
    Ok(w)
}
#[derive(Clone)]
struct Map {
    c: usize,
    h: usize,
    w: usize,
    x: Vec<f32>,
}
impl Map {
    fn at(&self, c: usize, y: isize, x: isize) -> f32 {
        if y < 0 || x < 0 || y >= self.h as isize || x >= self.w as isize {
            0.
        } else {
            self.x[(c * self.h + y as usize) * self.w + x as usize]
        }
    }
}
fn ai(n: &Node, k: &str) -> Res<i64> {
    if let Some(Attr::Int(v)) = n.attrs.get(k) {
        Ok(*v)
    } else {
        Err(format!("missing attr {} {k}", n.name))
    }
}
fn ais(n: &Node, k: &str) -> Res<Vec<i64>> {
    if let Some(Attr::Ints(v)) = n.attrs.get(k) {
        Ok(v.clone())
    } else {
        Err(format!("missing attr {} {k}", n.name))
    }
}
fn af(n: &Node, k: &str) -> Res<f32> {
    if let Some(Attr::Float(v)) = n.attrs.get(k) {
        Ok(*v)
    } else {
        Err(format!("missing attr {} {k}", n.name))
    }
}
fn wt(g: &Graph, n: &str) -> Res<Vec<f32>> {
    g.tensors
        .get(n)
        .ok_or_else(|| format!("missing tensor {n}"))?
        .f32_values()
}
fn qmatrix(x: &[f64]) -> Res<(Vec<i64>, f64)> {
    let m = x.iter().map(|v| v.abs()).fold(0f64, f64::max);
    if !m.is_finite() {
        return Err("nonfinite qmatrix".into());
    }
    let scale = if m == 0. {
        1.
    } else {
        2f64.powi((4. / m).log2().floor().clamp(-200., 200.) as i32)
    };
    let v = x
        .iter()
        .map(|v| (v * scale * 4294967296.).round() as i64)
        .collect::<Vec<_>>();
    if v.iter().any(|x| x.unsigned_abs() >= 1 << 36) {
        return Err("apeiron bound".into());
    }
    Ok((v, scale))
}
struct Conv {
    oc: usize,
    ic: usize,
    kh: usize,
    kw: usize,
    sy: usize,
    sx: usize,
    pt: usize,
    pl: usize,
    pb: usize,
    pr: usize,
    weight: Vec<f64>,
    bias: Vec<f64>,
}
impl Conv {
    fn read(g: &Graph, n: &Node, x: &Map) -> Res<Self> {
        if n.op != "Conv" || ai(n, "group")? != 1 || ais(n, "dilations")? != [1, 1] {
            return Err("unsupported prefix conv".into());
        }
        let t = g
            .tensors
            .get(n.inputs.get(1).ok_or("conv weight")?)
            .ok_or("conv tensor")?;
        if t.dims.len() != 4 {
            return Err("conv rank".into());
        }
        let d = t.dims.iter().map(|&v| v as usize).collect::<Vec<_>>();
        if d[1] != x.c || ais(n, "kernel_shape")? != [d[2] as i64, d[3] as i64] {
            return Err("conv kernel extent".into());
        }
        let s = ais(n, "strides")?;
        let p = ais(n, "pads")?;
        if s.len() != 2 || s.iter().any(|v| *v <= 0) || p.len() != 4 || p.iter().any(|v| *v < 0) {
            return Err("conv geometry".into());
        }
        let bias = if n.inputs.len() == 3 {
            wt(g, n.inputs[2])?.into_iter().map(f64::from).collect()
        } else {
            vec![0.; d[0]]
        };
        Ok(Self {
            oc: d[0],
            ic: d[1],
            kh: d[2],
            kw: d[3],
            sy: s[0] as usize,
            sx: s[1] as usize,
            pt: p[0] as usize,
            pl: p[1] as usize,
            pb: p[2] as usize,
            pr: p[3] as usize,
            weight: t.f32_values()?.into_iter().map(f64::from).collect(),
            bias,
        })
    }
    fn shape(&self, x: &Map) -> Res<(usize, usize)> {
        let h = x.h + self.pt + self.pb;
        let w = x.w + self.pl + self.pr;
        if h < self.kh || w < self.kw {
            return Err("conv underflow".into());
        }
        Ok(((h - self.kh) / self.sy + 1, (w - self.kw) / self.sx + 1))
    }
    fn scalar(&self, x: &Map) -> Res<Map> {
        let (h, w) = self.shape(x)?;
        let mut out = vec![0f32; self.oc * h * w];
        let k = self.ic * self.kh * self.kw;
        for o in 0..self.oc {
            for y in 0..h {
                for z in 0..w {
                    let mut sum = self.bias[o];
                    for i in 0..self.ic {
                        for dy in 0..self.kh {
                            for dx in 0..self.kw {
                                let p = x.at(
                                    i,
                                    (y * self.sy + dy) as isize - self.pt as isize,
                                    (z * self.sx + dx) as isize - self.pl as isize,
                                );
                                let v = self.weight[o * k + (i * self.kh + dy) * self.kw + dx];
                                sum += f64::from(p) * v
                            }
                        }
                    }
                    out[(o * h + y) * w + z] = sum as f32
                }
            }
        }
        Ok(Map {
            c: self.oc,
            h,
            w,
            x: out,
        })
    }
    fn compiled_reference(&self, x: &Map) -> Res<Map> {
        let (h, w) = self.shape(x)?;
        let k = self.ic * self.kh * self.kw;
        let mut a = Vec::with_capacity(h * w * k);
        for y in 0..h {
            for z in 0..w {
                for i in 0..self.ic {
                    for dy in 0..self.kh {
                        for dx in 0..self.kw {
                            a.push(f64::from(x.at(
                                i,
                                (y * self.sy + dy) as isize - self.pt as isize,
                                (z * self.sx + dx) as isize - self.pl as isize,
                            )))
                        }
                    }
                }
            }
        }
        let (a, sa) = qmatrix(&a)?;
        let (b, sb) = qmatrix(&self.weight)?;
        let c = nous::learn::solve::gemm::gemm_nt(&a, &b, h * w, k, self.oc)
            .map_err(|e| format!("conv gemm {e:?}"))?;
        let mut out = vec![0f32; self.oc * h * w];
        for i in 0..h * w {
            for j in 0..self.oc {
                out[j * h * w + i] =
                    (c[i * self.oc + j] as f64 / 4294967296. / sa / sb + self.bias[j]) as f32
            }
        }
        Ok(Map {
            c: self.oc,
            h,
            w,
            x: out,
        })
    }

    fn compiled(&self, x: &Map) -> Res<Map> {
        let (h, w) = self.shape(x)?;
        let k = self.ic * self.kh * self.kw;
        // Encode each source activation once into shared Q32.32 grid, then admit exact borrowed/padded panel.
        // The verified prefix uses stride2 kernel3 pad1, so every input coordinate is covered.
        if self.kh != 3
            || self.kw != 3
            || self.sy != 2
            || self.sx != 2
            || self.pt != 1
            || self.pl != 1
            || self.pb != 1
            || self.pr != 1
        {
            return self.compiled_reference(x);
        }
        let xm = x.x.iter().map(|v| v.abs() as f64).fold(0f64, f64::max);
        let sa = if xm == 0. {
            1.
        } else {
            2f64.powi((4. / xm).log2().floor().clamp(-200., 200.) as i32)
        };
        let qx =
            x.x.iter()
                .map(|v| (*v as f64 * sa * 4294967296.).round() as i64)
                .collect::<Vec<_>>();
        if qx.iter().any(|v| v.unsigned_abs() >= 1 << 36) {
            return Err("encoded source bound".into());
        }
        let mut a = vec![0i64; h * w * k];
        for y in 0..h {
            for z in 0..w {
                let row = &mut a[(y * w + z) * k..(y * w + z + 1) * k];
                let mut p = 0;
                for i in 0..self.ic {
                    for dy in 0..3 {
                        let yy = (2 * y + dy).wrapping_sub(1);
                        if yy >= x.h {
                            p += 3;
                            continue;
                        }
                        for dx in 0..3 {
                            let xx = (2 * z + dx).wrapping_sub(1);
                            if xx < x.w {
                                row[p] = qx[(i * x.h + yy) * x.w + xx]
                            }
                            p += 1;
                        }
                    }
                }
            }
        }
        let (b, sb) = qmatrix(&self.weight)?;
        let c = nous::learn::solve::gemm::gemm_nt(&a, &b, h * w, k, self.oc)
            .map_err(|e| format!("conv gemm {e:?}"))?;
        let mut out = vec![0f32; self.oc * h * w];
        for i in 0..h * w {
            for j in 0..self.oc {
                out[j * h * w + i] =
                    (c[i * self.oc + j] as f64 / 4294967296. / sa / sb + self.bias[j]) as f32
            }
        }
        Ok(Map {
            c: self.oc,
            h,
            w,
            x: out,
        })
    }
    fn fold_bn(&mut self, b: &BN) {
        let k = self.ic * self.kh * self.kw;
        for o in 0..self.oc {
            let alpha = b.gamma[o] as f64 / (b.var[o] as f64 + b.eps as f64).sqrt();
            let beta = b.beta[o] as f64 - alpha * b.mean[o] as f64;
            for i in 0..k {
                self.weight[o * k + i] *= alpha
            }
            self.bias[o] = self.bias[o] * alpha + beta;
        }
    }
}
struct BN {
    gamma: Vec<f32>,
    beta: Vec<f32>,
    mean: Vec<f32>,
    var: Vec<f32>,
    eps: f32,
}
impl BN {
    fn read(g: &Graph, n: &Node, c: usize) -> Res<Self> {
        if n.op != "BatchNormalization" || n.inputs.len() != 5 {
            return Err("prefix BN".into());
        }
        let b = Self {
            gamma: wt(g, n.inputs[1])?,
            beta: wt(g, n.inputs[2])?,
            mean: wt(g, n.inputs[3])?,
            var: wt(g, n.inputs[4])?,
            eps: af(n, "epsilon")?,
        };
        if [&b.gamma, &b.beta, &b.mean, &b.var]
            .iter()
            .any(|v| v.len() != c)
            || b.eps <= 0.
            || b.var.iter().any(|v| *v < 0.)
        {
            return Err("BN extent".into());
        }
        Ok(b)
    }
    fn apply(&self, x: &mut Map) {
        for (c, a) in x.x.chunks_exact_mut(x.h * x.w).enumerate() {
            let alpha = self.gamma[c] as f64 / (self.var[c] as f64 + self.eps as f64).sqrt();
            let beta = self.beta[c] as f64;
            let mean = self.mean[c] as f64;
            for v in a {
                *v = (alpha * (*v as f64 - mean) + beta) as f32
            }
        }
    }
}
fn gelu(g: &Graph, x: &mut Map) -> Res<()> {
    let ops = ["Identity", "Div", "Erf", "Add", "Mul", "Mul"];
    if g.nodes[2..8].iter().zip(ops).any(|(n, o)| n.op != o) {
        return Err("GELU source closure".into());
    }
    let den = wt(g, g.nodes[3].inputs[1])?;
    let one = wt(g, g.nodes[5].inputs[1])?;
    let half = wt(g, g.nodes[7].inputs[1])?;
    if den.len() != 1 || one != [1.] || half != [0.5] || den[0] <= 0. {
        return Err("GELU constants".into());
    }
    // Preserve explicit F32 ONNX arithmetic order after independent f64 libm erf.
    for v in &mut x.x {
        let z = *v / den[0];
        let a = libm::erf(f64::from(z)) as f32;
        *v = (*v * (a + one[0])) * half[0];
    }
    Ok(())
}
fn diff(name: &str, a: &Map, b: &Map) -> Res<(f64, f64)> {
    if (a.c, a.h, a.w) != (b.c, b.h, b.w) {
        return Err("map shape mismatch".into());
    }
    let mut max = 0f64;
    let mut rms = 0.;
    let mut mag = 0f64;
    for (&x, &y) in a.x.iter().zip(&b.x) {
        if !x.is_finite() || !y.is_finite() {
            return Err("nonfinite activation".into());
        }
        let d = (f64::from(x) - f64::from(y)).abs();
        max = max.max(d);
        rms += d * d;
        mag = mag.max(f64::from(x.abs()));
    }
    let rms = (rms / a.x.len() as f64).sqrt();
    println!(
        "PREFIX {name} shape={}x{}x{} values={} max_abs={max:.9} rms={rms:.9} max_ref={mag:.9}",
        a.c,
        a.h,
        a.w,
        a.x.len()
    );
    if max > 0.001 + mag * 1e-5 {
        return Err(format!("prefix tolerance failed {name}"));
    }
    Ok((max, rms))
}
fn write_map(p: &Path, m: &Map) -> Res<()> {
    let v = m.x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
    fs::write(p, v).map_err(|e| e.to_string())
}
fn prefix(g: &Graph, input: &Path, w: usize, out: &Path) -> Res<()> {
    let b = fs::read(input).map_err(|e| e.to_string())?;
    if w < 1 || w > 3200 || b.len() != 3 * 48 * w * 4 {
        return Err("input extent".into());
    }
    let sha = hex(sha256(&b));
    println!("NCHW sha={sha} shape=1x3x48x{w}");
    let x = Map {
        c: 3,
        h: 48,
        w,
        x: b.chunks_exact(4)
            .map(|v| f32::from_le_bytes(v.try_into().unwrap()))
            .collect(),
    };
    if x.x.iter().any(|v| !v.is_finite() || v.abs() > 1.001) {
        return Err("input normalization".into());
    }
    let mut conv = Conv::read(g, &g.nodes[0], &x)?;
    let bn = BN::read(g, &g.nodes[1], conv.oc)?;
    let t = Instant::now();
    let scalar = conv.scalar(&x)?;
    let scalar_time = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let compiled = conv.compiled(&x)?;
    let compiled_time = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let old = conv.compiled_reference(&x)?;
    let old_time = t.elapsed().as_secs_f64();
    if compiled.x != old.x {
        return Err("Q32 panel parity".into());
    }
    println!("COMPILED_PANEL exact_parity=true old_s={old_time:.6} direct_s={compiled_time:.6}");
    diff("Conv.0", &scalar, &compiled)?;
    println!("CONV0 scalar_s={scalar_time:.6} apeiron_s={compiled_time:.6}");
    let mut ref1 = scalar;
    bn.apply(&mut ref1);
    conv.fold_bn(&bn);
    let mut fused = conv.compiled(&x)?;
    if fused.x != conv.compiled_reference(&x)?.x {
        return Err("fused Q32 panel parity".into());
    }
    diff("ConvBN.0", &ref1, &fused)?;
    gelu(g, &mut ref1)?;
    gelu(g, &mut fused)?;
    diff("GELU.0", &ref1, &fused)?;
    // Operator 8 is the second real Conv and 9 real BN. Compare native fused prefix through both.
    let mut cv2 = Conv::read(g, &g.nodes[8], &ref1)?;
    let bn2 = BN::read(g, &g.nodes[9], cv2.oc)?;
    let mut ref2 = cv2.scalar(&ref1)?;
    bn2.apply(&mut ref2);
    cv2.fold_bn(&bn2);
    let fused2 = cv2.compiled(&fused)?;
    if fused2.x != cv2.compiled_reference(&fused)?.x {
        return Err("second Q32 panel parity".into());
    }
    diff("ConvBN.1", &ref2, &fused2)?;
    write_map(&out.join("prefix-scalar.f32"), &ref2)?;
    write_map(&out.join("prefix-apeiron.f32"), &fused2)?;
    println!("PREFIX_CLOSURE nodes=0..9 independent_scalar_and_compiled_verified");
    Ok(())
}

fn admit_source_bytes(bytes: &[u8]) -> Res<String> {
    if bytes.len() > 76_554_979 {
        return Err("model extent".into());
    }
    let sha = hex(sha256(bytes));
    let ok = match sha.as_str() {
        "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e" => {
            bytes.len() == 9880512
        }
        "92f0b7785e64fc9090106a241cf4c1eb97472824558272751b88a2a4476d3a08" => {
            bytes.len() == 13418787
        }
        "5371ee1ddaa7983cc62d0818d99e982b6804638c85e4f960d59a574094e172e5" => {
            bytes.len() == 8048799
        }
        "cb789212ce96c69d3e74728ae4309d179281d68cb3945d0616b67cafab41c986" => {
            bytes.len() == 7912311
        }
        "9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba" => {
            bytes.len() == 76_554_979
        }
        "eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1" => {
            bytes.len() == 62_032_837
        }
        "9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6"
        | "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634"
        | "193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8"
        | "27ccd15d20a753652273a49e36b75530477687738dd503edce5f4e2b819a4d36" => {
            bytes.len() <= 32_000_000
        }
        _ => false,
    };
    if !ok {
        return Err("unexpected model identity/extent".into());
    }
    Ok(sha)
}
fn run() -> Res<()> {
    let a = std::env::args().collect::<Vec<_>>();
    if a.len() == 7 && a[1] == "--batch" {
        let b = fs::read(&a[2]).map_err(|e| e.to_string())?;
        admit_source_bytes(&b)?;
        let g = graph(&b)?;
        return runtime::batch(
            &g,
            Path::new(&a[3]),
            Path::new(&a[4]),
            Path::new(&a[5]),
            match a[6].as_str() {
                "fast" | "fast-ctc" => true,
                "q32" => false,
                _ => return Err("batch mode".into()),
            },
            a[6] == "fast-ctc",
        );
    }
    if a.len() != 3 && a.len() != 6 && a.len() != 7 {
        return Err("admit model.onnx output [input width prefix-output-dir]".into());
    }
    let t = Instant::now();
    let b = fs::read(&a[1]).map_err(|e| e.to_string())?;
    let sha = admit_source_bytes(&b)?;
    let g = graph(&b)?;
    println!(
        "MODEL sha={sha} bytes={} ir={} opset={} tensors={} nodes={}",
        b.len(),
        g.ir,
        g.opset,
        g.tensors.len(),
        g.nodes.len()
    );
    println!("INPUT {:?}\nOUTPUT {:?}", g.inputs, g.outputs);
    let mut dtypes = BTreeMap::new();
    let mut ops = BTreeMap::new();
    let mut bytes = 0usize;
    let mut total = 0usize;
    for t in g.tensors.values() {
        *dtypes.entry(t.ty).or_insert(0usize) += 1;
        bytes += t.raw.len();
        total += t.count;
    }
    for n in &g.nodes {
        *ops.entry(n.op).or_insert(0usize) += 1;
    }
    println!("TENSOR_TYPES {dtypes:?} values={total} bytes={bytes}\nOP_COUNTS {ops:?}");
    for (i, n) in g.nodes.iter().enumerate() {
        println!(
            "NODE {i} {} {} domain={} inputs={:?} outputs={:?} attrs={:?}",
            n.name,
            n.op,
            n.domain,
            n.inputs,
            n.outputs,
            n.attrs
                .iter()
                .map(|(k, v)| match v {
                    Attr::Int(x) => format!("{k}={x}"),
                    Attr::Ints(x) => format!("{k}={x:?}"),
                    Attr::Float(x) => format!("{k}={x}"),
                    Attr::String(x) => format!("{k}={x}"),
                    Attr::Tensor(x) => format!("{k}=tensor({:?},type={})", x.dims, x.ty),
                })
                .collect::<Vec<_>>()
        )
    }
    for t in g.tensors.values() {
        println!(
            "TENSOR {} dims={:?} ty={} offset={} bytes={} sha={}",
            t.name,
            t.dims,
            t.ty,
            t.raw.as_ptr() as usize - b.as_ptr() as usize,
            t.raw.len(),
            hex(sha256(t.raw))
        )
    }
    fs::write(Path::new(&a[2]), manifest(&g, &sha)?).map_err(|e| e.to_string())?;
    println!("ADMITTED seconds={:.6}", t.elapsed().as_secs_f64());
    if a.len() == 7 {
        runtime::full(
            &g,
            Path::new(&a[3]),
            a[4].parse().map_err(|_| "width")?,
            Path::new(&a[5]),
            Some(Path::new(&a[6])),
        )?;
    } else if a.len() == 6 {
        let out = Path::new(&a[5]);
        fs::create_dir_all(out).map_err(|e| e.to_string())?;
        prefix(
            &g,
            Path::new(&a[3]),
            a[4].parse().map_err(|_| "width")?,
            out,
        )?;
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_fixed_packed_exact() {
        let b = [0x0a, 0x03, 0x01, 0x82, 0x01, 0x15, 0, 0, 0x80, 0x3f];
        let f = fields(&b).unwrap();
        assert_eq!(ints(&f, 1).unwrap(), vec![1, 130]);
        assert_eq!(fixed32(f[1].value).unwrap(), 1.);
        if let Value::Bytes(x) = f[0].value {
            assert_eq!(x.as_ptr(), b[2..].as_ptr())
        } else {
            panic!()
        }
    }
    #[test]
    fn malformed_wire_refused() {
        assert!(fields(&[0]).is_err());
        assert!(fields(&[0x0a, 0xff, 0xff]).is_err());
        assert!(fields(&[0x15, 1, 2]).is_err());
        assert!(fields(&[0x0b]).is_err());
        assert!(fields(&[0x08, 0x80]).is_err());
    }
    #[test]
    fn bound_limit() {
        let mut c = Cursor::new(&[8, 1, 16, 2], 1);
        assert!(c.next_field().unwrap().is_some());
        assert!(c.next_field().is_err());
    }
    #[test]
    fn wrong_wire_kind() {
        let f = fields(&[8, 1]).unwrap();
        assert!(bytes(f[0].value).is_err());
        assert!(fixed32(f[0].value).is_err());
    }
    #[test]
    fn duplicate_singular() {
        let f = fields(&[8, 1, 8, 2]).unwrap();
        assert!(one(&f, 1).is_err());
    }
    #[test]
    fn tensor_extent_refusal() {
        let b = [8, 2, 16, 1, 66, 1, b'x', 74, 4, 0, 0, 0, 0];
        assert!(Tensor::parse(&b, true).is_err())
    }
    #[test]
    fn tensor_nonfinite_refusal() {
        let b = [8, 1, 16, 1, 66, 1, b'x', 74, 4, 0, 0, 0x80, 0x7f];
        assert!(Tensor::parse(&b, true).is_err())
    }
    #[test]
    fn conv_compiled_panel_parity() {
        let x = Map {
            c: 1,
            h: 5,
            w: 7,
            x: (0..35).map(|v| (v as f32 - 17.) / 17.).collect(),
        };
        let c = Conv {
            oc: 2,
            ic: 1,
            kh: 3,
            kw: 3,
            sy: 2,
            sx: 2,
            pt: 1,
            pl: 1,
            pb: 1,
            pr: 1,
            weight: (0..18).map(|v| (v as f64 - 8.) / 8.).collect(),
            bias: vec![0.25, 0.5],
        };
        assert_eq!(
            c.compiled(&x).unwrap().x,
            c.compiled_reference(&x).unwrap().x
        )
    }
}
