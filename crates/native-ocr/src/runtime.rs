use super::*;
include!("gelu.rs");
use std::cell::{OnceCell, RefCell};
use std::sync::Arc;
include!("lower.rs");
#[derive(Clone, Debug)]
struct V {
    dims: Vec<usize>,
    x: Arc<Vec<f32>>,
    i: Option<Arc<Vec<i64>>>,
}
fn product(d: &[usize]) -> Res<usize> {
    let n = d
        .iter()
        .try_fold(1usize, |a, &b| a.checked_mul(b))
        .ok_or("extent overflow")?;
    if n > 64_000_000 {
        return Err("activation budget".into());
    }
    Ok(n)
}
impl V {
    fn new(dims: Vec<usize>, x: Vec<f32>) -> Res<Self> {
        if product(&dims)? != x.len() {
            return Err("activation shape".into());
        }
        if x.iter().any(|v| !v.is_finite()) {
            return Err("nonfinite activation".into());
        }
        Ok(Self {
            dims,
            x: Arc::new(x),
            i: None,
        })
    }
    fn new_i(dims: Vec<usize>, x: Vec<i64>) -> Res<Self> {
        if product(&dims)? != x.len() {
            return Err("I64 shape".into());
        }
        Ok(Self {
            dims,
            x: Arc::new(vec![]),
            i: Some(Arc::new(x)),
        })
    }
    fn len(&self) -> usize {
        self.i.as_ref().map_or(self.x.len(), |x| x.len())
    }
    fn ints(&self) -> Res<&[i64]> {
        self.i
            .as_deref()
            .map(|a| a.as_slice())
            .ok_or("expected I64".into())
    }
    fn floats(&self) -> Res<&[f32]> {
        if self.i.is_some() {
            Err("expected F32".into())
        } else {
            Ok(&self.x)
        }
    }
    fn alias(&self, dims: Vec<usize>) -> Res<Self> {
        if product(&dims)? != self.len() {
            return Err("alias shape".into());
        }
        Ok(Self {
            dims,
            x: self.x.clone(),
            i: self.i.clone(),
        })
    }
}
fn strides(d: &[usize]) -> Vec<usize> {
    let mut s = vec![1; d.len()];
    for i in (1..d.len()).rev() {
        s[i - 1] = s[i] * d[i]
    }
    s
}
fn binary(a: &V, b: &V, op: impl Fn(f32, f32) -> f32) -> Res<V> {
    a.floats()?;
    b.floats()?;
    if a.dims == b.dims {
        return V::new(
            a.dims.clone(),
            a.x.iter()
                .zip(b.x.iter())
                .map(|(&x, &y)| op(x, y))
                .collect(),
        );
    }
    if a.x.len() == 1 {
        return V::new(b.dims.clone(), b.x.iter().map(|&y| op(a.x[0], y)).collect());
    }
    if b.x.len() == 1 {
        return V::new(a.dims.clone(), a.x.iter().map(|&x| op(x, b.x[0])).collect());
    }
    let n = a.dims.len().max(b.dims.len());
    let mut ad = vec![1; n - a.dims.len()];
    ad.extend(&a.dims);
    let mut bd = vec![1; n - b.dims.len()];
    bd.extend(&b.dims);
    let mut d = vec![1; n];
    for i in 0..n {
        if ad[i] != bd[i] && ad[i] != 1 && bd[i] != 1 {
            return Err("broadcast mismatch".into());
        }
        d[i] = ad[i].max(bd[i]);
    }
    // Common NCHW per-channel scale/bias uses contiguous spatial spans.
    if n == 4 && ad == d && bd == [1, d[1], 1, 1] {
        let mut z = Vec::with_capacity(a.x.len());
        let hw = d[2] * d[3];
        for (i, p) in a.x.chunks_exact(hw).enumerate() {
            let v = b.x[i % d[1]];
            z.extend(p.iter().map(|&x| op(x, v)))
        }
        return V::new(d, z);
    }
    if n == 4 && bd == d && ad == [1, d[1], 1, 1] {
        let mut z = Vec::with_capacity(b.x.len());
        let hw = d[2] * d[3];
        for (i, p) in b.x.chunks_exact(hw).enumerate() {
            let v = a.x[i % d[1]];
            z.extend(p.iter().map(|&x| op(v, x)))
        }
        return V::new(d, z);
    }
    if ad == d && bd[..n - 1].iter().all(|&x| x == 1) && bd[n - 1] == d[n - 1] {
        return V::new(
            d,
            a.x.iter()
                .enumerate()
                .map(|(i, &x)| op(x, b.x[i % b.x.len()]))
                .collect(),
        );
    }
    let ad_s = strides(&ad);
    let bd_s = strides(&bd);
    let ds = strides(&d);
    let len = product(&d)?;
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let mut aidx = 0;
        let mut bidx = 0;
        for j in 0..n {
            let c = (i / ds[j]) % d[j];
            if ad[j] != 1 {
                aidx += c * ad_s[j]
            }
            if bd[j] != 1 {
                bidx += c * bd_s[j]
            }
        }
        out.push(op(a.x[aidx], b.x[bidx]))
    }
    V::new(d, out)
}
fn unary(a: &V, f: impl Fn(f32) -> f32) -> Res<V> {
    a.floats()?;
    V::new(a.dims.clone(), a.x.iter().map(|&x| f(x)).collect())
}
// Exact exported learned affine/HardSwish block. Match source graph use and
// operand ordering rather than fitting constants or collapsing non-associative
// operations. The optional lowering preserves each original f32 rounding.
fn affine_hswish_shape<'a>(
    v: &[Node<'a>],
    uses: &BTreeMap<&'a str, usize>,
    vals: &BTreeMap<&'a str, V>,
) -> bool {
    const OPS: [&str; 12] = [
        "Add",
        "Identity",
        "Mul",
        "Identity",
        "Add",
        "Identity",
        "HardSigmoid",
        "Mul",
        "Mul",
        "Identity",
        "Add",
        "Identity",
    ];
    const ARITY: [usize; 12] = [2, 1, 2, 1, 2, 1, 1, 2, 2, 1, 2, 1];
    if v.len() != 12
        || !v.iter().map(|n| n.op).eq(OPS)
        || v.iter()
            .zip(ARITY)
            .any(|(n, k)| n.inputs.len() != k || n.outputs.len() != 1)
    {
        return false;
    }
    if v.iter().enumerate().any(|(i, n)| {
        (!n.domain.is_empty() && n.domain != "ai.onnx")
            || if i == 6 {
                n.attrs.len() != 2
                    || !n.attrs.contains_key("alpha")
                    || !n.attrs.contains_key("beta")
            } else {
                !n.attrs.is_empty()
            }
    }) {
        return false;
    }
    if v.iter().enumerate().any(|(i, n)| {
        vals.contains_key(n.outputs[0]) || v[..i].iter().any(|p| p.outputs[0] == n.outputs[0])
    }) {
        return false;
    }
    if v[..11]
        .iter()
        .enumerate()
        .any(|(i, n)| uses.get(n.outputs[0]) != Some(&(if i == 5 { 2 } else { 1 })))
    {
        return false;
    }
    // Operand order follows the exported block exactly. No reassociation/FMA.
    let o = |i: usize| v[i].outputs[0];
    v[1].inputs[0] == o(0)
        && v[2].inputs[1] == o(1)
        && v[3].inputs[0] == o(2)
        && v[4].inputs[0] == o(3)
        && v[5].inputs[0] == o(4)
        && v[6].inputs[0] == o(5)
        && v[7].inputs[0] == o(6)
        && v[7].inputs[1] == o(5)
        && v[8].inputs[1] == o(7)
        && v[9].inputs[0] == o(8)
        && v[10].inputs[0] == o(9)
        && v[11].inputs[0] == o(10)
}

fn affine_hswish_kernel(
    a: &V,
    bias: &V,
    scale1: f32,
    bias1: f32,
    alpha: f32,
    beta: f32,
    scale2: f32,
    bias2: f32,
) -> Res<Option<V>> {
    if a.i.is_some()
        || bias.i.is_some()
        || a.dims.len() != 4
        || a.dims[0] != 1
        || a.dims[2] == 0
        || a.dims[3] == 0
        || a.dims[1] == 0
        || a.x.len() <= 1 // Scalar-left broadcast preserves the original output rank.
        || !(bias.x.len() == 1 || bias.dims == [1, a.dims[1], 1, 1])
    {
        return Ok(None);
    }
    // A model-independent conservative bound certifies every intermediate
    // without scanning seven materialized arrays. |x|<=2^40 and all parameters
    // <=2^16: even allowing a full factor-two for each rounded addition or
    // product, the largest intermediate is <2^90, well inside finite f32.
    // Outside the certified box use the original per-op finite checks.
    const PARAM_LIMIT: f32 = 65_536.;
    const INPUT_LIMIT: f32 = 1_099_511_627_776.;
    if ![scale1, bias1, alpha, beta, scale2, bias2]
        .iter()
        .chain(bias.x.iter())
        .all(|x| x.abs() <= PARAM_LIMIT)
    {
        return Ok(None);
    }
    let hw = a.dims[2] * a.dims[3];
    let mut out = Vec::with_capacity(a.x.len());
    let mut bounded = true;
    for (c, plane) in a.x.chunks_exact(hw).enumerate() {
        let b = if bias.x.len() == 1 {
            bias.x[0]
        } else {
            bias.x[c]
        };
        for &x in plane {
            bounded &= x.abs() <= INPUT_LIMIT;
            let y0 = x + b;
            let y1 = scale1 * y0;
            let y2 = y1 + bias1;
            let h = (alpha * y2 + beta).clamp(0., 1.);
            let y3 = h * y2;
            let y4 = scale2 * y3;
            let y5 = y4 + bias2;
            out.push(y5);
        }
    }
    if !bounded {
        return Ok(None);
    }
    if out.len() != a.x.len() {
        return Err("activation shape".into());
    }
    Ok(Some(V {
        dims: a.dims.clone(),
        x: Arc::new(out),
        i: None,
    }))
}

fn try_affine_hswish<'a>(
    v: &[Node<'a>],
    vals: &BTreeMap<&'a str, V>,
    uses: &BTreeMap<&'a str, usize>,
) -> Res<Option<V>> {
    if !affine_hswish_shape(v, uses, vals) {
        return Ok(None);
    }
    let scalar = |k| {
        vals.get(k)
            .filter(|x| x.i.is_none() && x.x.len() == 1)
            .map(|x| x.x[0])
    };
    let (Some(a), Some(b), Some(s1), Some(b1), Some(s2), Some(b2)) = (
        vals.get(v[0].inputs[0]),
        vals.get(v[0].inputs[1]),
        scalar(v[2].inputs[0]),
        scalar(v[4].inputs[1]),
        scalar(v[8].inputs[0]),
        scalar(v[10].inputs[1]),
    ) else {
        return Ok(None);
    };
    let alpha = af(&v[6], "alpha")?;
    let beta = af(&v[6], "beta")?;
    affine_hswish_kernel(a, b, s1, b1, alpha, beta, s2, b2)
}

fn axes(n: &Node, k: &str, rank: usize) -> Res<Vec<usize>> {
    let a = ais(n, k)?;
    let mut out = vec![];
    for x in a {
        let v = if x < 0 { x + rank as i64 } else { x };
        if v < 0 || v >= rank as i64 || out.contains(&(v as usize)) {
            return Err("axis bounds".into());
        }
        out.push(v as usize)
    }
    Ok(out)
}
fn norm_axes(raw: &[i64], rank: usize) -> Res<Vec<usize>> {
    let mut out = Vec::with_capacity(raw.len());
    for &x in raw {
        let v = if x < 0 { x + rank as i64 } else { x };
        if v < 0 || v >= rank as i64 || out.contains(&(v as usize)) {
            return Err("axis bounds".into());
        }
        out.push(v as usize)
    }
    Ok(out)
}
fn axis_arg(n: &Node, p: &[&V], allow_missing: bool) -> Res<Option<Vec<i64>>> {
    if p.len() == 2 {
        if n.attrs.contains_key("axes") || p[1].dims.len() != 1 {
            return Err("axes source or shape".into());
        }
        return Ok(Some(p[1].ints()?.to_vec()));
    }
    if p.len() != 1 {
        return Err("axes arity".into());
    }
    if n.attrs.contains_key("axes") {
        return Ok(Some(ais(n, "axes")?));
    }
    if allow_missing {
        Ok(None)
    } else {
        Err("missing axes".into())
    }
}
fn transposev(a: &V, perm: &[usize]) -> Res<V> {
    if perm.len() != a.dims.len() {
        return Err("transpose rank".into());
    }
    let d = perm.iter().map(|&i| a.dims[i]).collect::<Vec<_>>();
    let ss = strides(&a.dims);
    let ds = strides(&d);
    let index = |i: usize| {
        let mut j = 0;
        for k in 0..d.len() {
            j += (i / ds[k] % d[k]) * ss[perm[k]]
        }
        j
    };
    if let Some(x) = &a.i {
        V::new_i(d.clone(), (0..x.len()).map(|i| x[index(i)]).collect())
    } else {
        V::new(d.clone(), (0..a.x.len()).map(|i| a.x[index(i)]).collect())
    }
}
fn bn(a: &V, p: &[V], eps: f32) -> Res<V> {
    if a.dims.len() < 2 || p.len() != 4 || eps <= 0. {
        return Err("BN shape".into());
    }
    let c = a.dims[1];
    if p.iter().any(|v| v.x.len() != c) || p[3].x.iter().any(|v| *v < 0.) {
        return Err("BN params".into());
    }
    let sz = product(&a.dims[2..])?;
    let mut out = Vec::with_capacity(a.x.len());
    for (i, x) in a.x.chunks_exact(sz).enumerate() {
        let j = i % c;
        let alpha = p[0].x[j] as f64 / (p[3].x[j] as f64 + eps as f64).sqrt();
        let beta = p[1].x[j] as f64;
        let mean = p[2].x[j] as f64;
        out.extend(x.iter().map(|v| (alpha * (*v as f64 - mean) + beta) as f32))
    }
    V::new(a.dims.clone(), out)
}
fn reduce_mean(a: &V, n: &Node) -> Res<V> {
    a.floats()?;
    let ax = axes(n, "axes", a.dims.len())?;
    let keep = if let Some(Attr::Int(v)) = n.attrs.get("keepdims") {
        *v != 0
    } else {
        true
    };
    let rank = a.dims.len();
    let tail = if ax == [rank - 1] {
        1
    } else if rank == 4 && ax == [2, 3] {
        2
    } else {
        return Err("unsupported mean axis".into());
    };
    let z = product(&a.dims[rank - tail..])?;
    let out =
        a.x.chunks_exact(z)
            .map(|v| (v.iter().map(|x| *x as f64).sum::<f64>() / z as f64) as f32)
            .collect();
    let mut d = a.dims[..rank - tail].to_vec();
    if keep {
        d.extend(vec![1; tail])
    }
    V::new(d, out)
}
fn pool(a: &V, n: &Node) -> Res<V> {
    if a.dims.len() != 4
        || n.attrs
            .get("ceil_mode")
            .map_or(Ok(0), |_| ai(n, "ceil_mode"))?
            != 0
        || ai(n, "count_include_pad")? != 0
        || ais(n, "pads")? != [0, 0, 0, 0]
    {
        return Err("unsupported pool source".into());
    }
    let k = ais(n, "kernel_shape")?;
    let s = ais(n, "strides")?;
    if k.len() != 2 || s.len() != 2 || k.iter().chain(&s).any(|x| *x <= 0) {
        return Err("pool geometry".into());
    }
    let (kh, kw, sy, sx) = (k[0] as usize, k[1] as usize, s[0] as usize, s[1] as usize);
    let (h, w) = (a.dims[2], a.dims[3]);
    if h < kh || w < kw {
        return Err("pool empty".into());
    }
    let (oh, ow) = ((h - kh) / sy + 1, (w - kw) / sx + 1);
    let mut out = vec![];
    for p in a.x.chunks_exact(h * w) {
        for y in 0..oh {
            for x in 0..ow {
                let mut z = 0f64;
                for dy in 0..kh {
                    for dx in 0..kw {
                        z += p[(y * sy + dy) * w + x * sx + dx] as f64
                    }
                }
                out.push((z / (kh * kw) as f64) as f32)
            }
        }
    }
    V::new(vec![a.dims[0], a.dims[1], oh, ow], out)
}
fn maxpool(a: &V, n: &Node) -> Res<V> {
    a.floats()?;
    if a.dims.len() != 4 || ai(n, "ceil_mode")? != 0 {
        return Err("maxpool source shape".into());
    }
    let k = ais(n, "kernel_shape")?;
    let s = ais(n, "strides")?;
    if k.len() != 2 || s.len() != 2 || k.iter().chain(&s).any(|x| *x <= 0) {
        return Err("maxpool extent".into());
    }
    let (kh, kw, sy, sx) = (k[0] as usize, k[1] as usize, s[0] as usize, s[1] as usize);
    let (h, w) = (a.dims[2], a.dims[3]);
    if !matches!(n.attrs.get("auto_pad"), Some(Attr::String("SAME_UPPER"))) {
        return Err("maxpool auto_pad".into());
    }
    let (oh, ow) = (h.div_ceil(sy), w.div_ceil(sx));
    let ph = ((oh - 1) * sy + kh).saturating_sub(h);
    let pw = ((ow - 1) * sx + kw).saturating_sub(w);
    let (pt, pl) = (ph / 2, pw / 2);
    let mut out = vec![];
    for p in a.x.chunks_exact(h * w) {
        for y in 0..oh {
            for x in 0..ow {
                let mut z = f32::NEG_INFINITY;
                for dy in 0..kh {
                    let yy = (y * sy + dy).wrapping_sub(pt);
                    if yy >= h {
                        continue;
                    }
                    for dx in 0..kw {
                        let xx = (x * sx + dx).wrapping_sub(pl);
                        if xx < w {
                            z = z.max(p[yy * w + xx])
                        }
                    }
                }
                out.push(z)
            }
        }
    }
    V::new(vec![a.dims[0], a.dims[1], oh, ow], out)
}
fn reshape(a: &V, b: &V) -> Res<V> {
    let dims = b.ints()?;
    let mut d = vec![];
    let mut infer = None;
    let mut known = 1usize;
    for (i, &v) in dims.iter().enumerate() {
        let v = if v == 0 {
            *a.dims.get(i).ok_or("reshape zero axis")?
        } else if v == -1 {
            if infer.replace(i).is_some() {
                return Err("reshape multiple -1".into());
            }
            1
        } else if v > 0 {
            usize::try_from(v).map_err(|_| "reshape size")?
        } else {
            return Err("reshape negative".into());
        };
        known = known.checked_mul(v).ok_or("reshape overflow")?;
        d.push(v)
    }
    if let Some(i) = infer {
        if known == 0 || a.len() % known != 0 {
            return Err("reshape inferred extent".into());
        }
        d[i] = a.len() / known
    }
    a.alias(d)
}
fn concat(p: &[&V], n: &Node) -> Res<V> {
    if p.is_empty() {
        return Err("concat empty".into());
    }
    let rank = p[0].dims.len();
    let ax = ai(n, "axis")?;
    let ax = if ax < 0 { ax + rank as i64 } else { ax };
    if ax < 0 || ax >= rank as i64 {
        return Err("concat axis".into());
    }
    let ax = ax as usize;
    let mut d = p[0].dims.clone();
    d[ax] = 0;
    for a in p {
        if a.dims.len() != rank
            || a.i.is_some() != p[0].i.is_some()
            || (0..rank).any(|i| i != ax && a.dims[i] != p[0].dims[i])
        {
            return Err("concat shape/type".into());
        }
        d[ax] += a.dims[ax]
    }
    let outer = product(&d[..ax])?;
    let inner = product(&d[ax + 1..])?;
    if p[0].i.is_some() {
        let mut z = vec![];
        for i in 0..outer {
            for a in p {
                let len = a.dims[ax] * inner;
                z.extend_from_slice(&a.ints()?[i * len..(i + 1) * len])
            }
        }
        V::new_i(d, z)
    } else {
        let mut z = vec![];
        for i in 0..outer {
            for a in p {
                let len = a.dims[ax] * inner;
                z.extend_from_slice(&a.floats()?[i * len..(i + 1) * len])
            }
        }
        V::new(d, z)
    }
}
fn slice(a: &V, p: &[&V]) -> Res<V> {
    if p.len() < 2 || p.len() > 4 {
        return Err("slice inputs".into());
    }
    let starts = p[0].ints()?;
    let ends = p[1].ints()?;
    let rank = a.dims.len();
    let default = (0..starts.len() as i64).collect::<Vec<_>>();
    let ax = if p.len() > 2 { p[2].ints()? } else { &default };
    let steps_default = vec![1i64; starts.len()];
    let steps = if p.len() > 3 {
        p[3].ints()?
    } else {
        &steps_default
    };
    if starts.len() != ends.len() || starts.len() != ax.len() || starts.len() != steps.len() {
        return Err("slice extent".into());
    }
    let mut d = a.dims.clone();
    let mut st = vec![0usize; rank];
    let mut step = vec![1usize; rank];
    let mut seen = BTreeSet::new();
    for j in 0..ax.len() {
        let i = if ax[j] < 0 {
            ax[j] + rank as i64
        } else {
            ax[j]
        };
        if i < 0 || i >= rank as i64 || steps[j] <= 0 || !seen.insert(i) {
            return Err("slice axis/step".into());
        }
        let i = i as usize;
        let len = a.dims[i] as i64;
        let clamp = |x: i64| {
            if x < 0 {
                x.saturating_add(len).clamp(0, len)
            } else {
                x.min(len)
            }
        };
        let l = clamp(starts[j]);
        let r = clamp(ends[j]);
        d[i] = ((r - l).max(0) as usize).div_ceil(steps[j] as usize);
        st[i] = l as usize;
        step[i] = steps[j] as usize
    }
    let ds = strides(&d);
    let ss = strides(&a.dims);
    let len = product(&d)?;
    let index = |i: usize| {
        let mut j = 0;
        for k in 0..rank {
            j += (st[k] + (i / ds[k] % d[k]) * step[k]) * ss[k]
        }
        j
    };
    if a.i.is_some() {
        let x = a.ints()?;
        V::new_i(d.clone(), (0..len).map(|i| x[index(i)]).collect())
    } else {
        V::new(d.clone(), (0..len).map(|i| a.x[index(i)]).collect())
    }
}
fn softmax(a: &V, n: &Node) -> Res<V> {
    let rank = a.dims.len();
    let axis = ai(n, "axis")?;
    if axis != rank as i64 - 1 && axis != -1 {
        return Err("softmax axis".into());
    }
    let k = *a.dims.last().ok_or("softmax rank")?;
    let mut out = vec![];
    for x in a.x.chunks_exact(k) {
        let max = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mut p = x
            .iter()
            .map(|v| libm::exp(f64::from(*v - max)))
            .collect::<Vec<_>>();
        let den = p.iter().sum::<f64>();
        for v in &mut p {
            *v /= den
        }
        out.extend(p.into_iter().map(|v| v as f32))
    }
    V::new(a.dims.clone(), out)
}
fn q32_scale(a: &[f32]) -> Res<f64> {
    let m = a.iter().map(|v| v.abs() as f64).fold(0f64, f64::max);
    if !m.is_finite() {
        return Err("q32 nonfinite".into());
    }
    let scale = if m == 0. {
        1.
    } else {
        2f64.powi((4. / m).log2().floor().clamp(-200., 200.) as i32)
    };
    Ok(scale)
}
fn q32_value(x: f32, scale: f64) -> i64 {
    (x as f64 * scale * 4294967296.).round() as i64
}
fn q32(a: &[f32]) -> Res<(Vec<i64>, f64)> {
    let scale = q32_scale(a)?;
    let q = a.iter().map(|&x| q32_value(x, scale)).collect::<Vec<_>>();
    if q.iter().any(|x| x.unsigned_abs() >= 1 << 36) {
        return Err("q32 source bound".into());
    }
    Ok((q, scale))
}
struct QWeight {
    q: Vec<i64>,
    s: f64,
}
/// The immutable decoded F32 weight is authoritative. Validate the original
/// Q32 admission gate without allocating its alternative representation;
/// materialize the exact diagnostic/fallback weight only when that path runs.
struct LazyQWeight {
    source: Arc<Vec<f32>>,
    scale: f64,
    resolved: OnceCell<QWeight>,
}
impl LazyQWeight {
    fn admit(v: &V) -> Res<Self> {
        let a = v.floats()?;
        let scale = q32_scale(a)?;
        if a.iter()
            .any(|&x| q32_value(x, scale).unsigned_abs() >= 1 << 36)
        {
            return Err("q32 source bound".into());
        }
        Ok(Self {
            source: v.x.clone(),
            scale,
            resolved: OnceCell::new(),
        })
    }
    fn resolve(&self) -> &QWeight {
        self.resolved.get_or_init(|| QWeight {
            q: self
                .source
                .iter()
                .map(|&x| q32_value(x, self.scale))
                .collect(),
            s: self.scale,
        })
    }
}
struct Executor<'a> {
    g: &'a Graph<'a>,
    weights: BTreeMap<&'a str, V>,
    qw: BTreeMap<&'a str, LazyQWeight>,
    uses: BTreeMap<&'a str, usize>,
    packed: BTreeMap<&'a str, apeiron::crt_complex::gemm_i8::F32PackedB>,
    direct_nchw: bool,
    fused_affine_hswish: bool,
    lowered: bool,
    spatial: RefCell<BTreeMap<SpatialKey, Arc<SpatialPlan>>>,
    policy: apeiron::crt_complex::gemm_i8::F32GemmPolicy,
}
impl<'a> Executor<'a> {
    fn new(g: &'a Graph<'a>) -> Res<Self> {
        let mut weights = BTreeMap::new();
        for t in g.tensors.values() {
            let dims = t.dims.iter().map(|&x| x as usize).collect();
            let v = if t.ty == 1 {
                V::new(dims, t.f32_values()?)?
            } else if t.ty == 7 {
                V::new_i(
                    dims,
                    t.raw
                        .chunks_exact(8)
                        .map(|x| i64::from_le_bytes(x.try_into().unwrap()))
                        .collect(),
                )?
            } else {
                return Err("runtime dtype".into());
            };
            weights.insert(t.name, v);
        }
        // Opset 7 exports immutable initializers as typed Constant nodes rather than GraphProto.initializer.
        // Admit exact payloads once through Wirefold's existing Tensor parser, preserve signed integer identity.
        for n in &g.nodes {
            if n.op == "Constant" {
                if !n.inputs.is_empty() || n.outputs.len() != 1 || n.attrs.len() != 1 {
                    return Err("constant source arity".into());
                }
                let Some(Attr::Tensor(t)) = n.attrs.get("value") else {
                    return Err("constant typed value".into());
                };
                let dims = t.dims.iter().map(|&x| x as usize).collect();
                let v = match t.ty {
                    1 => V::new(dims, t.f32_values()?)?,
                    7 => V::new_i(
                        dims,
                        t.raw
                            .chunks_exact(8)
                            .map(|x| i64::from_le_bytes(x.try_into().unwrap()))
                            .collect(),
                    )?,
                    6 => V::new_i(
                        dims,
                        t.raw
                            .chunks_exact(4)
                            .map(|x| i32::from_le_bytes(x.try_into().unwrap()) as i64)
                            .collect(),
                    )?,
                    _ => return Err("runtime constant dtype".into()),
                };
                if weights.insert(n.outputs[0], v).is_some() {
                    return Err("constant duplicate".into());
                }
            } else if n.op == "Identity" && n.inputs.len() == 1 && n.outputs.len() == 1 {
                if let Some(v) = weights.get(n.inputs[0]).cloned() {
                    if weights.insert(n.outputs[0], v).is_some() {
                        return Err("constant identity duplicate".into());
                    }
                }
            }
        }
        let mut qw = BTreeMap::new();
        for n in &g.nodes {
            if matches!(n.op, "Conv" | "MatMul") {
                let name = n.inputs[1];
                if !qw.contains_key(name) {
                    if let Some(w) = weights.get(name) {
                        qw.insert(name, LazyQWeight::admit(w)?);
                    } else if n.op == "Conv" {
                        return Err("dynamic conv weight".into());
                    }
                }
            }
        }
        for n in &g.nodes {
            if n.op == "MatMul" {
                let name = n.inputs[1];
                if weights.get(name).is_some_and(|w| w.dims.len() != 2) {
                    return Err("matmul weight rank".into());
                }
            }
        }
        let mut uses = BTreeMap::new();
        for n in &g.nodes {
            for &i in &n.inputs {
                *uses.entry(i).or_insert(0) += 1
            }
        }
        for (o, _, _) in &g.outputs {
            *uses.entry(o).or_insert(0) += 1
        }
        let mut packed = BTreeMap::new();
        for n in &g.nodes {
            let Some(&name) = n.inputs.get(1) else {
                continue;
            };
            if n.op == "Conv" {
                let w = &weights[name];
                if ai(n, "group")? == 1 {
                    let cols = w.dims[0];
                    packed.entry(name).or_insert_with(|| {
                        apeiron::crt_complex::gemm_i8::F32PackedB::new(&w.x, cols, w.x.len() / cols)
                    });
                }
            } else if n.op == "MatMul" {
                if let Some(w) = weights.get(name) {
                    let (k, cols) = (w.dims[0], w.dims[1]);
                    packed.entry(name).or_insert_with(|| {
                        // Keep exactly the original N×K transpose/order for the pack's
                        // scalar and small-row fallback. Plan owns it; do not retain a
                        // second transpose in the executor.
                        let bt = (0..cols * k)
                            .map(|i| w.x[(i % k) * cols + i / k])
                            .collect::<Vec<_>>();
                        apeiron::crt_complex::gemm_i8::F32PackedB::new(&bt, cols, k)
                    });
                }
            }
        }
        Ok(Self {
            g,
            weights,
            qw,
            uses,
            packed,
            direct_nchw: std::env::var_os("OCR_DIRECT_NCHW").is_some(),
            fused_affine_hswish: std::env::var_os("OCR_FUSED_AFFINE_HSWISH").is_some(),
            lowered: std::env::var_os("OCR_LOWERED").is_some(),
            spatial: RefCell::new(BTreeMap::new()),
            policy: apeiron::crt_complex::gemm_i8::F32GemmPolicy {
                threads: std::env::var("APEIRON_THREADS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| {
                        std::thread::available_parallelism()
                            .map(std::num::NonZeroUsize::get)
                            .unwrap_or(1)
                    }),
                avx512: std::env::var_os("APEIRON_F32_AVX512").is_some(),
            },
        })
    }
    fn conv(&self, a: &V, w: &V, b: Option<&V>, n: &Node, scalar: bool, fast: bool) -> Res<V> {
        if a.dims.len() != 4
            || a.dims[0] != 1
            || w.dims.len() != 4
            || ais(n, "dilations")? != [1, 1]
        {
            return Err("conv dimension/dilation".into());
        }
        let (ic, h, wi) = (a.dims[1], a.dims[2], a.dims[3]);
        let (oc, icg, kh, kw) = (w.dims[0], w.dims[1], w.dims[2], w.dims[3]);
        let gr = ai(n, "group")? as usize;
        if !(gr == 1 && icg == ic || gr == ic && gr == oc && icg == 1) {
            return Err(format!("unsupported conv groups {gr}"));
        }
        if ais(n, "kernel_shape")? != [kh as i64, kw as i64] {
            return Err("conv kernel".into());
        }
        let s = ais(n, "strides")?;
        if s.len() != 2 || s.iter().any(|&v| v <= 0) {
            return Err("conv stride".into());
        }
        let p = if matches!(n.attrs.get("auto_pad"), Some(Attr::String("SAME_UPPER"))) {
            let oh = h.div_ceil(s[0] as usize);
            let ow = wi.div_ceil(s[1] as usize);
            let ph = ((oh - 1) * s[0] as usize + kh).saturating_sub(h);
            let pw = ((ow - 1) * s[1] as usize + kw).saturating_sub(wi);
            vec![
                (ph / 2) as i64,
                (pw / 2) as i64,
                (ph - ph / 2) as i64,
                (pw - pw / 2) as i64,
            ]
        } else {
            ais(n, "pads")?
        };
        if p.len() != 4 || p.iter().any(|&v| v < 0) {
            return Err("conv geometry".into());
        }
        let (sy, sx, pt, pl, pb, pr) = (
            s[0] as usize,
            s[1] as usize,
            p[0] as usize,
            p[1] as usize,
            p[2] as usize,
            p[3] as usize,
        );
        if h + pt + pb < kh || wi + pl + pr < kw {
            return Err("conv extent".into());
        }
        let (oh, ow) = ((h + pt + pb - kh) / sy + 1, (wi + pl + pr - kw) / sx + 1);
        let mut z = vec![0f32; product(&[1, oc, oh, ow])?];
        let prof = std::env::var_os("OCR_CONV_PROFILE").is_some();
        let start = Instant::now();
        let mut panel_secs = 0.;
        let mut gemm_secs = 0.;
        let mut layout_secs = 0.;
        let bias = |j| -> f64 { b.map_or(0., |v| v.x[j] as f64) };
        if b.is_some_and(|v| v.x.len() != oc) {
            return Err("conv bias".into());
        }
        if fast && gr > 1 && sx == 1 {
            for o in 0..oc {
                for y in 0..oh {
                    let out = &mut z[(o * oh + y) * ow..(o * oh + y + 1) * ow];
                    out.fill(bias(o) as f32);
                    for dy in 0..kh {
                        let yy = (y * sy + dy).wrapping_sub(pt);
                        if yy >= h {
                            continue;
                        }
                        for dx in 0..kw {
                            let start = pl.saturating_sub(dx);
                            let end = ow.min(wi + pl - dx.min(wi + pl));
                            if end <= start {
                                continue;
                            }
                            let v = w.x[(o * kh + dy) * kw + dx];
                            let left = start + dx - pl;
                            let row = &a.x[(o * h + yy) * wi + left
                                ..(o * h + yy) * wi + left + (end - start)];
                            for (dst, &src) in out[start..end].iter_mut().zip(row) {
                                *dst += v * src
                            }
                        }
                    }
                }
            }
        } else if self.direct_nchw
            && fast
            && gr == 1
            && kh == 1
            && kw == 1
            && sy == 1
            && sx == 1
            && pt == 0
            && pl == 0
            && pb == 0
            && pr == 0
        {
            // Existing NCHW planes are the K×N right operand of W·X. Compile directly.
            let plan = apeiron::crt_complex::gemm_i8::F32PackedB::from_kn(&a.x, oh * ow, ic);
            plan.multiply_with_policy(&w.x, &mut z, oc, self.policy);
            for j in 0..oc {
                let b = bias(j) as f32;
                for v in &mut z[j * oh * ow..(j + 1) * oh * ow] {
                    *v += b
                }
            }
        } else if fast
            && gr == 1
            && oh
                .checked_mul(ow)
                .and_then(|m| m.checked_mul(ic))
                .and_then(|n| n.checked_mul(kh))
                .and_then(|n| n.checked_mul(kw))
                .is_none_or(|n| n > 64_000_000)
        {
            // Bounded source lowering: retain exact row and K order without allocating the full im2col image.
            // Keep original activation limit and immutable Apeiron filter panel; only this transient is tiled.
            let (ps, gs, ls) = bounded_spatial_convolution(
                &a.x,
                ic,
                h,
                wi,
                kh,
                kw,
                sy,
                sx,
                pt,
                pl,
                oh,
                ow,
                oc,
                &self.packed[n.inputs[1]],
                self.policy,
                &mut z,
                |j| bias(j) as f32,
                4_194_304,
            )?;
            panel_secs = ps;
            gemm_secs = gs;
            layout_secs = ls;
        } else if fast && gr == 1 {
            let _panel_budget = product(&[oh, ow, ic, kh, kw])?;
            let mut tmp = vec![0f32; z.len()];
            // Parallel kernel splits M rows: split image positions rather than output channels so each
            // worker packs the small immutable filter panel, not the entire activation panel.
            if self.lowered {
                let key = SpatialKey {
                    h,
                    w: wi,
                    kh,
                    kw,
                    sy,
                    sx,
                    pt,
                    pl,
                    oh,
                    ow,
                };
                let plan = {
                    self.spatial
                        .borrow_mut()
                        .entry(key)
                        .or_insert_with(|| Arc::new(SpatialPlan::new(key)))
                        .clone()
                };
                let left = plan.lower(&a.x, ic);
                panel_secs = start.elapsed().as_secs_f64();
                let gstart = Instant::now();
                self.packed[n.inputs[1]].multiply_packed_a_with_policy(
                    &left,
                    &mut tmp,
                    self.policy,
                );
                gemm_secs = gstart.elapsed().as_secs_f64();
            } else {
                let panel = panel_exact(&a.x, ic, h, wi, kh, kw, sy, sx, pt, pl, pb, pr, oh, ow);
                panel_secs = start.elapsed().as_secs_f64();
                let gstart = Instant::now();
                self.packed[n.inputs[1]].multiply_with_policy(
                    &panel,
                    &mut tmp,
                    oh * ow,
                    self.policy,
                );
                gemm_secs = gstart.elapsed().as_secs_f64();
            }
            let lstart = Instant::now();
            for j0 in (0..oc).step_by(32) {
                for i0 in (0..oh * ow).step_by(32) {
                    for j in j0..(j0 + 32).min(oc) {
                        let b = bias(j) as f32;
                        for i in i0..(i0 + 32).min(oh * ow) {
                            z[j * oh * ow + i] = tmp[i * oc + j] + b;
                        }
                    }
                }
            }
            layout_secs = lstart.elapsed().as_secs_f64();
        } else if scalar || gr > 1 {
            // Group-depthwise has a tiny local contraction; no im2col or dense matrix expansion.
            for o in 0..oc {
                let oo = if gr == 1 { 0 } else { o };
                for y in 0..oh {
                    for x in 0..ow {
                        let mut sum = bias(o);
                        for i in 0..icg {
                            for dy in 0..kh {
                                let yy = (y * sy + dy).wrapping_sub(pt);
                                if yy >= h {
                                    continue;
                                }
                                for dx in 0..kw {
                                    let xx = (x * sx + dx).wrapping_sub(pl);
                                    if xx < wi {
                                        sum += a.x[((oo + i) * h + yy) * wi + xx] as f64
                                            * w.x[((o * icg + i) * kh + dy) * kw + dx] as f64
                                    }
                                }
                            }
                        }
                        z[(o * oh + y) * ow + x] = sum as f32
                    }
                }
            }
        } else {
            let (qx, sa) = q32(&a.x)?;
            let k = ic * kh * kw;
            let mut panel = vec![0i64; product(&[oh, ow, k])?];
            for y in 0..oh {
                for x in 0..ow {
                    let r = &mut panel[(y * ow + x) * k..(y * ow + x + 1) * k];
                    let mut i = 0;
                    for c in 0..ic {
                        for dy in 0..kh {
                            let yy = (y * sy + dy).wrapping_sub(pt);
                            if yy >= h {
                                i += kw;
                                continue;
                            }
                            for dx in 0..kw {
                                let xx = (x * sx + dx).wrapping_sub(pl);
                                if xx < wi {
                                    r[i] = qx[(c * h + yy) * wi + xx]
                                }
                                i += 1
                            }
                        }
                    }
                }
            }
            let b = self.qw.get(n.inputs[1]).ok_or("conv qweights")?.resolve();
            let y = nous::learn::solve::gemm::gemm_nt(&panel, &b.q, oh * ow, k, oc)
                .map_err(|e| format!("conv gemm {e:?}"))?;
            let mul = 1. / (4294967296. * sa * b.s);
            for i in 0..oh * ow {
                for j in 0..oc {
                    z[j * oh * ow + i] = (y[i * oc + j] as f64 * mul + bias(j)) as f32
                }
            }
        }
        if prof {
            eprintln!("CONV {} ic={} h={} w={} oc={} kh={} kw={} sy={} sx={} gr={} total={:.6} panel={:.6} gemm={:.6} layout={:.6}",n.name,ic,h,wi,oc,kh,kw,sy,sx,gr,start.elapsed().as_secs_f64(),panel_secs,gemm_secs,layout_secs);
        }
        V::new(vec![1, oc, oh, ow], z)
    }
    fn matmul(&self, a: &V, b: &V, n: &Node, scalar: bool, fast: bool) -> Res<V> {
        a.floats()?;
        b.floats()?;
        let ar = a.dims.len();
        let br = b.dims.len();
        if ar < 2 || br < 2 {
            return Err("matmul rank".into());
        }
        let m = a.dims[ar - 2];
        let k = a.dims[ar - 1];
        if k != b.dims[br - 2] {
            return Err("matmul inner extent".into());
        }
        let cols = b.dims[br - 1];
        let ba = product(&a.dims[..ar - 2])?;
        let bb = product(&b.dims[..br - 2])?;
        if bb != 1 && a.dims[..ar - 2] != b.dims[..br - 2] {
            return Err("matmul batch extent".into());
        }
        let mut out = vec![0f32; product(&[ba, m, cols])?];
        for i in 0..ba {
            let aa = &a.x[i * m * k..(i + 1) * m * k];
            let j = if bb == 1 { 0 } else { i };
            let bb = &b.x[j * k * cols..(j + 1) * k * cols];
            let dst = &mut out[i * m * cols..(i + 1) * m * cols];
            if fast {
                if let Some(plan) = self.packed.get(n.inputs[1]) {
                    plan.multiply_with_policy(aa, dst, m, self.policy);
                } else {
                    let bt = (0..cols * k)
                        .map(|i| bb[(i % k) * cols + i / k])
                        .collect::<Vec<_>>();
                    let mut tmp = vec![0f32; dst.len()];
                    apeiron::crt_complex::gemm_i8::gemm_f32_nt(&bt, aa, &mut tmp, cols, m, k);
                    for j in 0..cols {
                        for i in 0..m {
                            dst[i * cols + j] = tmp[j * m + i]
                        }
                    }
                }
            } else if scalar {
                for i in 0..m {
                    for j in 0..cols {
                        let mut v = 0.;
                        for l in 0..k {
                            v += aa[i * k + l] as f64 * bb[l * cols + j] as f64
                        }
                        dst[i * cols + j] = v as f32
                    }
                }
            } else {
                let (q, s) = q32(aa)?;
                let qb;
                let b = if let Some(v) = self.qw.get(n.inputs[1]) {
                    v.resolve()
                } else {
                    let (q, s) = q32(bb)?;
                    qb = QWeight { q, s };
                    &qb
                };
                let v = nous::learn::solve::gemm::gemm_nn(&q, &b.q, m, k, cols)
                    .map_err(|e| format!("matmul gemm {e:?}"))?;
                let mul = 1. / (4294967296. * s * b.s);
                for (i, &v) in v.iter().enumerate() {
                    dst[i] = (v as f64 * mul) as f32
                }
            }
        }
        let mut dims = a.dims[..ar - 2].to_vec();
        dims.extend([m, cols]);
        V::new(dims, out)
    }
    fn run(&self, x: V, scalar: bool, fast: bool, profile: bool, ctc_only: bool) -> Res<V> {
        self.spatial.borrow_mut().clear();
        let mut vals = self.weights.clone();
        let mut uses = self.uses.clone();
        if self.g.inputs.len() != 1 || self.g.outputs.len() != 1 {
            return Err("graph input/output count".into());
        }
        vals.insert(self.g.inputs[0].0, x);
        let mut perf = BTreeMap::<&str, (usize, f64)>::new();
        let mut skip_until = 0;
        for (i, n) in self.g.nodes.iter().enumerate() {
            if i < skip_until || n.op == "Constant" {
                continue;
            }
            if fast && self.fused_affine_hswish && i + 11 < self.g.nodes.len() {
                let v = &self.g.nodes[i..i + 12];
                let t = Instant::now();
                if let Some(y) = try_affine_hswish(v, &vals, &uses)? {
                    vals.insert(v[11].outputs[0], y);
                    // Every intermediate is private to this block; all original
                    // input-use accounting still runs, including graph fanouts.
                    for node in v {
                        for &input in &node.inputs {
                            let count = uses.get_mut(input).ok_or("affine fused uses")?;
                            *count -= 1;
                            if *count == 0 {
                                vals.remove(input);
                            }
                        }
                    }
                    let st = perf.entry("ExactAffineHardSwish").or_insert((0, 0.));
                    st.0 += 1;
                    st.1 += t.elapsed().as_secs_f64();
                    skip_until = i + 12;
                    continue;
                }
            }
            if fast && i + 5 < self.g.nodes.len() {
                let v = &self.g.nodes[i..i + 6];
                let chain = v
                    .iter()
                    .map(|n| n.op)
                    .eq(["Identity", "Div", "Erf", "Add", "Mul", "Mul"]);
                if chain
                    && v.iter().all(|n| n.outputs.len() == 1)
                    && v[0].inputs.len() == 1
                    && v[1].inputs.len() == 2
                    && v[2].inputs.len() == 1
                    && v[3].inputs.len() == 2
                    && v[4].inputs.len() == 2
                    && v[5].inputs.len() == 2
                    && v[1].inputs[0] == v[0].outputs[0]
                    && v[2].inputs[0] == v[1].outputs[0]
                    && v[3].inputs[0] == v[2].outputs[0]
                    && v[4].inputs[0] == v[0].outputs[0]
                    && v[4].inputs[1] == v[3].outputs[0]
                    && v[5].inputs[0] == v[4].outputs[0]
                    && uses.get(v[0].outputs[0]) == Some(&2)
                    && v[1..5].iter().all(|n| uses.get(n.outputs[0]) == Some(&1))
                {
                    let den = vals
                        .get(v[1].inputs[1])
                        .filter(|x| x.x.len() == 1)
                        .map(|x| x.x[0]);
                    let one = vals
                        .get(v[3].inputs[1])
                        .filter(|x| x.x.len() == 1)
                        .map(|x| x.x[0]);
                    let half = vals
                        .get(v[5].inputs[1])
                        .filter(|x| x.x.len() == 1)
                        .map(|x| x.x[0]);
                    if let (Some(den), Some(1.), Some(0.5)) = (den, one, half) {
                        if den > 0. {
                            let t = Instant::now();
                            let a = vals.get(v[0].inputs[0]).ok_or("missing fused input")?;
                            let y = exact_gelu(a, den)?;
                            vals.insert(v[5].outputs[0], y);
                            for n in v {
                                for &q in &n.inputs {
                                    let c = uses.get_mut(q).ok_or("fused uses")?;
                                    *c -= 1;
                                    if *c == 0 {
                                        vals.remove(q);
                                    }
                                }
                            }
                            let st = perf.entry("ExactGELU").or_insert((0, 0.));
                            st.0 += 1;
                            st.1 += t.elapsed().as_secs_f64();
                            skip_until = i + 6;
                            continue;
                        }
                    }
                }
            }
            if n.outputs.len() != 1 {
                return Err(format!("node {i} outputs"));
            }
            let p = n
                .inputs
                .iter()
                .map(|v| {
                    vals.get(v)
                        .ok_or_else(|| format!("missing node input {i} {v}"))
                })
                .collect::<Res<Vec<_>>>()?;
            let t = Instant::now();
            let a = p[0];
            let y = match n.op {
                "Identity" => a.clone(),
                "Conv" => self.conv(a, p[1], p.get(2).copied(), n, scalar, fast)?,
                "MatMul" => self.matmul(a, p[1], n, scalar, fast)?,
                "Add" => binary(a, p[1], |x, y| x + y)?,
                "Sub" => binary(a, p[1], |x, y| x - y)?,
                "Pow" => binary(
                    a,
                    p[1],
                    |x, y| if y == 2. { x * x } else { libm::powf(x, y) },
                )?,
                "Mul" => binary(a, p[1], |x, y| x * y)?,
                "Div" => binary(a, p[1], |x, y| x / y)?,
                "Erf" => unary(a, |x| libm::erff(x))?,
                "Sqrt" => unary(a, |x| x.sqrt())?,
                "Sigmoid" => unary(a, |x| (1. / (1. + libm::exp(-f64::from(x)))) as f32)?,
                "Relu" => unary(a, |x| x.max(0.))?,
                "HardSigmoid" => {
                    let alpha = af(n, "alpha")?;
                    let beta = af(n, "beta")?;
                    unary(a, |x| (alpha * x + beta).clamp(0., 1.))?
                }
                "BatchNormalization" => {
                    let p = p[1..].iter().map(|v| (*v).clone()).collect::<Vec<_>>();
                    bn(a, &p, af(n, "epsilon")?)?
                }
                "GlobalAveragePool" => global_average(a)?,
                "Resize" => nearest_resize(a, p[1], p[2], n)?,
                "ConvTranspose" => transpose_conv(a, p[1], n, fast)?,
                "ReduceMean" => reduce_mean(a, n)?,
                "AveragePool" => pool(a, n)?,
                "MaxPool" => maxpool(a, n)?,
                "Shape" => V::new_i(
                    vec![a.dims.len()],
                    a.dims.iter().map(|&x| x as i64).collect(),
                )?,
                "Slice" if p.len() == 1 && self.g.opset <= 9 => {
                    if n.attrs
                        .keys()
                        .any(|&k| !matches!(k, "starts" | "ends" | "axes"))
                    {
                        return Err("legacy slice attribute".into());
                    }
                    let starts = ais(n, "starts")?;
                    let ends = ais(n, "ends")?;
                    let ax = if n.attrs.contains_key("axes") {
                        ais(n, "axes")?
                    } else {
                        (0..starts.len() as i64).collect()
                    };
                    let (starts, ends, ax) = (
                        V::new_i(vec![starts.len()], starts)?,
                        V::new_i(vec![ends.len()], ends)?,
                        V::new_i(vec![ax.len()], ax)?,
                    );
                    slice(a, &[&starts, &ends, &ax])?
                }
                "Slice" => slice(a, &p[1..])?,
                "Concat" => concat(&p, n)?,
                "Reshape" => reshape(a, p[1])?,
                "Squeeze" => {
                    let ax = match axis_arg(n, &p, true)? {
                        Some(raw) => norm_axes(&raw, a.dims.len())?,
                        None => a
                            .dims
                            .iter()
                            .enumerate()
                            .filter_map(|(i, &d)| (d == 1).then_some(i))
                            .collect(),
                    };
                    if ax.iter().any(|&i| a.dims[i] != 1) {
                        return Err("squeeze nonunit".into());
                    }
                    a.alias(
                        a.dims
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| !ax.contains(i))
                            .map(|(_, v)| *v)
                            .collect(),
                    )?
                }
                "Unsqueeze" => {
                    let raw = axis_arg(n, &p, false)?.ok_or("missing axes")?;
                    let r = a.dims.len().checked_add(raw.len()).ok_or("rank")?;
                    let ax = norm_axes(&raw, r)?;
                    let mut j = 0;
                    let mut d = vec![];
                    for i in 0..r {
                        if ax.contains(&i) {
                            d.push(1)
                        } else {
                            d.push(a.dims[j]);
                            j += 1
                        }
                    }
                    a.alias(d)?
                }
                "Transpose" => transposev(a, &axes(n, "perm", a.dims.len())?)?,
                "Softmax"
                    if ctc_only
                        && i + 1 == self.g.nodes.len()
                        && n.outputs[0] == self.g.outputs[0].0 =>
                {
                    if ai(n, "axis")? != a.dims.len() as i64 - 1 {
                        return Err("CTC axis".into());
                    }
                    a.clone()
                }
                "Softmax" => softmax(a, n)?,
                _ => return Err(format!("unimplemented source op {}", n.op)),
            };
            let elapsed = t.elapsed().as_secs_f64();
            let st = perf.entry(n.op).or_insert((0, 0.));
            st.0 += 1;
            st.1 += elapsed;
            vals.insert(n.outputs[0], y);
            for &v in &n.inputs {
                let q = uses.get_mut(v).ok_or("use count")?;
                *q -= 1;
                if *q == 0 {
                    vals.remove(v);
                }
            }
        }
        if profile {
            println!("RUNTIME_OP_TIMES {perf:?}")
        }
        vals.remove(self.g.outputs[0].0).ok_or("no output".into())
    }
}
fn load_input(p: &Path, w: usize) -> Res<V> {
    let b = fs::read(p).map_err(|e| e.to_string())?;
    if w < 1 || w > 3200 || b.len() != 3 * 48 * w * 4 {
        return Err("input shape".into());
    }
    V::new(
        vec![1, 3, 48, w],
        b.chunks_exact(4)
            .map(|v| f32::from_le_bytes(v.try_into().unwrap()))
            .collect(),
    )
}
fn pred(a: &V) -> Vec<usize> {
    let n = *a.dims.last().unwrap();
    a.x.chunks_exact(n)
        .map(|r| {
            r.iter()
                .enumerate()
                .max_by(|(i, x), (j, y)| x.total_cmp(y).then(j.cmp(i)))
                .unwrap()
                .0
        })
        .collect()
}
fn pred_logits_checked(a: &V) -> (Vec<usize>, usize) {
    let n = *a.dims.last().unwrap();
    let mut fallback = 0;
    let mut out = vec![];
    for x in a.x.chunks_exact(n) {
        let mut best = (f32::NEG_INFINITY, 0usize);
        let mut second = f32::NEG_INFINITY;
        for (i, &v) in x.iter().enumerate() {
            if v > best.0 {
                second = best.0;
                best = (v, i)
            } else if v > second {
                second = v
            }
        }
        // Top probability >=1/n and non-subnormal. If logit gap >1e-5, exp ratio of leading
        // vs runner-up exceeds worst binary32 rounding tie by >80x. Otherwise replay exact softmax.
        if f64::from(best.0) - f64::from(second) > 1e-5 {
            out.push(best.1)
        } else {
            fallback += 1;
            let mut p = x
                .iter()
                .map(|v| libm::exp(f64::from(*v - best.0)))
                .collect::<Vec<_>>();
            let den = p.iter().sum::<f64>();
            for v in &mut p {
                *v /= den
            }
            let i = p
                .iter()
                .enumerate()
                .max_by(|(i, x), (j, y)| (**x as f32).total_cmp(&(**y as f32)).then(j.cmp(i)))
                .unwrap()
                .0;
            out.push(i)
        }
    }
    (out, fallback)
}
fn ctc(a: &[usize]) -> Vec<usize> {
    let mut prev = usize::MAX;
    let mut out = vec![];
    for &x in a {
        if x != 0 && prev != x {
            out.push(x)
        }
        prev = x
    }
    out
}
fn delta(a: &V, b: &V) -> Res<(f64, f64, usize)> {
    if a.dims != b.dims {
        return Err(format!("output shape {:?} {:?}", a.dims, b.dims));
    }
    let mut max = 0f64;
    let mut mse = 0.;
    for (&x, &y) in a.x.iter().zip(b.x.iter()) {
        let d = (x as f64 - y as f64).abs();
        max = max.max(d);
        mse += d * d
    }
    let ap = pred(a);
    let bp = pred(b);
    let differ = ap.iter().zip(&bp).filter(|(a, b)| a != b).count();
    Ok((max, (mse / a.x.len() as f64).sqrt(), differ))
}
pub fn full(g: &Graph, input: &Path, w: usize, out: &Path, vendor: Option<&Path>) -> Res<()> {
    let t = Instant::now();
    let ex = Executor::new(g)?;
    println!("EXECUTOR_BUILD {:.6}s", t.elapsed().as_secs_f64());
    let x = load_input(input, w)?;
    let t = Instant::now();
    let a = ex.run(x.clone(), false, false, true, false)?;
    let apeiron_time = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let b = ex.run(x.clone(), true, false, true, false)?;
    let scalar_time = t.elapsed().as_secs_f64();
    let d = delta(&a, &b)?;
    println!("FULL shape={:?} apeiron_s={apeiron_time:.6} scalar_s={scalar_time:.6} max_abs={:.9} rms={:.9} top1_disagreement={} ctc_equal={}",a.dims,d.0,d.1,d.2,ctc(&pred(&a))==ctc(&pred(&b)));
    if let Some(p) = vendor {
        let v = fs::read(p).map_err(|e| e.to_string())?;
        let z = V::new(
            a.dims.clone(),
            v.chunks_exact(4)
                .map(|x| f32::from_le_bytes(x.try_into().unwrap()))
                .collect(),
        )?;
        let d = delta(&a, &z)?;
        let s = delta(&b, &z)?;
        println!("VENDOR sha={} max_abs={:.9} rms={:.9} top1_disagreement={} ctc_equal={} scalar_max={:.9} scalar_rms={:.9} scalar_top1={}",hex(sha256(&v)),d.0,d.1,d.2,ctc(&pred(&a))==ctc(&pred(&z)),s.0,s.1,s.2);
    }
    let mut fast_times = vec![];
    let mut fast = None;
    for i in 0..3 {
        let t = Instant::now();
        let f = ex.run(x.clone(), false, true, i == 0, false)?;
        fast_times.push(t.elapsed().as_secs_f64());
        fast = Some(f)
    }
    let f = fast.unwrap();
    fast_times.sort_by(f64::total_cmp);
    let d = delta(&f, &a)?;
    println!("FAST actual Apeiron F32 GEMM median_s={:.6} times={fast_times:?} max_abs_vs_q32={:.9} rms={:.9} top1_diff={} ctc_equal={}",fast_times[1],d.0,d.1,d.2,ctc(&pred(&f))==ctc(&pred(&a)));
    if let Some(p) = vendor {
        let v = fs::read(p).map_err(|e| e.to_string())?;
        let z = V::new(
            a.dims.clone(),
            v.chunks_exact(4)
                .map(|x| f32::from_le_bytes(x.try_into().unwrap()))
                .collect(),
        )?;
        let d = delta(&f, &z)?;
        println!(
            "FAST_VENDOR max_abs={:.9} rms={:.9} top1_diff={} ctc_equal={}",
            d.0,
            d.1,
            d.2,
            ctc(&pred(&f)) == ctc(&pred(&z))
        );
    }
    println!("CTC_IDS {:?}", ctc(&pred(&a)));
    let raw = a.x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
    fs::write(out, raw).map_err(|e| e.to_string())?;
    Ok(())
}
#[cfg(test)]
mod test {
    use super::*;
    #[test]
    fn broadcast_channel() {
        let a = V::new(vec![1, 2, 2, 2], vec![1.; 8]).unwrap();
        let b = V::new(vec![1, 2, 1, 1], vec![2., 3.]).unwrap();
        assert_eq!(
            *binary(&a, &b, |x, y| x * y).unwrap().x,
            vec![2., 2., 2., 2., 3., 3., 3., 3.]
        );
    }
    #[test]
    fn transpose_exact() {
        let a = V::new(vec![1, 2, 3], vec![1., 2., 3., 4., 5., 6.]).unwrap();
        assert_eq!(
            *transposev(&a, &[0, 2, 1]).unwrap().x,
            vec![1., 4., 2., 5., 3., 6.]
        );
    }
    #[test]
    fn ctc_margin_checked() {
        let a = V::new(
            vec![1, 3, 3],
            vec![1., 2., 0., 1., 1., -1., 0., 0.000005, -1.],
        )
        .unwrap();
        let (ids, f) = pred_logits_checked(&a);
        assert_eq!(ids, vec![1, 0, 1]);
        assert_eq!(f, 2)
    }
    #[test]
    fn ctc_blank_reset() {
        assert_eq!(ctc(&[0, 1, 1, 0, 1, 2, 2, 0]), vec![1, 1, 2]);
    }
}
pub fn dictionary(p: &Path) -> Res<Vec<String>> {
    let raw = fs::read_to_string(p).map_err(|e| e.to_string())?;
    if p.extension().and_then(|x| x.to_str()) == Some("json") {
        parse_qota_dictionary(&raw)
    } else {
        parse_dictionary(&raw)
    }
}
fn parse_qota_dictionary(raw: &str) -> Res<Vec<String>> {
    let t = wirefold::codec::syntax::parse_surface(wirefold::codec::syntax::Surface::Json, &raw)
        .map_err(|e| format!("{e:?}"))?;
    let SyntaxTerm::Bu(fields) = t else {
        return Err("mapping".into());
    };
    let Some((_, SyntaxTerm::Fourth(vals))) = fields.iter().find(|(k, _)| k == "character_list")
    else {
        return Err("character_list".into());
    };
    if vals.len() != 30246 {
        return Err("unexpected Qota dictionary length".into());
    }
    let mut out = Vec::with_capacity(vals.len());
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
            out.push(String::new())
        } else {
            out.push(s.clone())
        }
    }
    if out.last().is_none_or(|v| v != " ") {
        return Err("missing declared space".into());
    }
    Ok(out)
}

fn parse_dictionary(raw: &str) -> Res<Vec<String>> {
    let (_, block) = raw.split_once("\nPostProcess:\n").ok_or("postprocess")?;
    let t = wirefold::codec::syntax::parse_yaml(block).map_err(|e| format!("{e:?}"))?;
    let SyntaxTerm::Bu(fields) = t else {
        return Err("dictionary map".into());
    };
    let Some((_, SyntaxTerm::Fourth(vals))) = fields.iter().find(|(k, _)| k == "character_dict")
    else {
        return Err("dictionary".into());
    };
    let mut out = vec![String::new()];
    for v in vals {
        let s = match v {
            SyntaxTerm::B(Atom::Str(s) | Atom::Num(s)) => s,
            _ => return Err("unsupported dictionary scalar".into()),
        };
        if s.chars().count() != 1 {
            return Err("dictionary scalar".into());
        }
        out.push(s.clone())
    }
    out.push(" ".into());
    Ok(out)
}
fn edit(a: &str, b: &str) -> usize {
    let b = b.chars().collect::<Vec<_>>();
    let mut r = (0..=b.len()).collect::<Vec<_>>();
    for (i, x) in a.chars().enumerate() {
        let mut q = vec![i + 1; b.len() + 1];
        for (j, &y) in b.iter().enumerate() {
            q[j + 1] = (r[j + 1] + 1).min(q[j] + 1).min(r[j] + usize::from(x != y))
        }
        r = q
    }
    r[b.len()]
}
pub fn batch(g: &Graph, m: &Path, dict: &Path, out: &Path, fast: bool, ctc_only: bool) -> Res<()> {
    let d = dictionary(dict)?;
    let t = Instant::now();
    let e = Executor::new(g)?;
    println!(
        "BATCH_INIT {:.6}s classes={}",
        t.elapsed().as_secs_f64(),
        d.len()
    );
    let s = fs::read_to_string(m).map_err(|e| e.to_string())?;
    let mut rows = String::new();
    let (mut errors, mut chars, mut count, mut sec, mut fallbacks) =
        (0usize, 0usize, 0usize, 0f64, 0usize);
    for l in s.lines() {
        let z = l.split('\t').collect::<Vec<_>>();
        if z.len() != 3 {
            return Err("manifest fields".into());
        }
        let w = z[1].parse::<usize>().map_err(|_| "width")?;
        let x = load_input(Path::new(z[0]), w)?;
        let t = Instant::now();
        let y = e.run(
            x,
            false,
            fast,
            count == 0 && std::env::var_os("OCR_PROFILE").is_some(),
            ctc_only,
        )?;
        if *y.dims.last().unwrap() != d.len() {
            return Err("dictionary length does not match graph output".into());
        }
        let ids = if ctc_only {
            let (p, n) = pred_logits_checked(&y);
            fallbacks += n;
            ctc(&p)
        } else {
            ctc(&pred(&y))
        };
        sec += t.elapsed().as_secs_f64();
        let text = ids.iter().map(|&i| d[i].as_str()).collect::<String>();
        errors += edit(z[2], &text);
        chars += z[2].chars().count();
        count += 1;
        rows.push_str(z[2]);
        rows.push('\t');
        rows.push_str(&text);
        rows.push('\n');
        if count % 20 == 0 {
            println!("BATCH_PROGRESS lines={count} errors={errors}/{chars} infer_s={sec:.6}")
        }
    }
    fs::write(out, &rows).map_err(|e| e.to_string())?;
    println!("BATCH_FINAL fast={fast} ctc_only={ctc_only} fallbacks={fallbacks} lines={count} errors={errors}/{chars} cer={:.6}% infer_s={sec:.6}",100.*errors as f64/chars as f64);
    Ok(())
}
#[cfg(test)]
mod typed_shape_tests {
    use super::*;
    #[test]
    fn exact_reshape_i64_shape() {
        let a = V::new(vec![2, 3], vec![0.; 6]).unwrap();
        let b = V::new_i(vec![2], vec![0, -1]).unwrap();
        assert_eq!(reshape(&a, &b).unwrap().dims, vec![2, 3]);
        assert!(reshape(&a, &V::new_i(vec![2], vec![-1, -1]).unwrap()).is_err());
    }
    #[test]
    fn shape_slice_typed() {
        let a = V::new_i(vec![4], vec![1, 2, 3, 4]).unwrap();
        let st = V::new_i(vec![1], vec![1]).unwrap();
        let end = V::new_i(vec![1], vec![-1]).unwrap();
        let x = slice(&a, &[&st, &end]).unwrap();
        assert_eq!(x.ints().unwrap(), &[2, 3]);
    }
    #[test]
    fn i64_never_float() {
        let a = V::new_i(vec![], vec![i64::MAX]).unwrap();
        assert!(unary(&a, |x| x).is_err());
        assert_eq!(a.alias(vec![1]).unwrap().ints().unwrap(), &[i64::MAX]);
    }
    #[test]
    fn maxpool_same_upper_exact() {
        let a = V::new(vec![1, 1, 2, 2], vec![-4., -3., -2., -1.]).unwrap();
        let n = Node {
            name: "p",
            op: "MaxPool",
            domain: "",
            inputs: vec!["x"],
            outputs: vec!["y"],
            attrs: BTreeMap::from([
                ("auto_pad", Attr::String("SAME_UPPER")),
                ("ceil_mode", Attr::Int(0)),
                ("kernel_shape", Attr::Ints(vec![2, 2])),
                ("strides", Attr::Ints(vec![1, 1])),
            ]),
        };
        assert_eq!(*maxpool(&a, &n).unwrap().x, vec![-1., -1., -1., -1.]);
    }
}
#[cfg(test)]
mod dictionary_tests {
    use super::*;
    #[test]
    fn unicode_whitespace_is_a_label() {
        let d = wirefold::codec::syntax::parse_yaml("character_dict:\n- 　\n- \u{a0}\n- ' '\n")
            .unwrap();
        let SyntaxTerm::Bu(f) = d else { panic!() };
        let SyntaxTerm::Fourth(v) = &f[0].1 else {
            panic!()
        };
        assert_eq!(
            v,
            &vec![
                SyntaxTerm::B(Atom::Str("　".into())),
                SyntaxTerm::B(Atom::Str("\u{a0}".into())),
                SyntaxTerm::B(Atom::Str(" ".into()))
            ]
        );
    }
}
#[cfg(test)]
#[test]
fn immutable_packed_weight_exact() {
    use apeiron::crt_complex::gemm_i8::{gemm_f32_nt, F32PackedB};
    for (m, n, k) in [
        (1, 17, 31),
        (3, 33, 17),
        (4, 131, 259),
        (24, 125, 253),
        (47, 130, 267),
        (103, 129, 521),
    ] {
        let a = (0..m * k)
            .map(|i| ((i * 137 % 251) as f32 - 125.) / 127.)
            .collect::<Vec<_>>();
        let b = (0..n * k)
            .map(|i| ((i * 113 % 239) as f32 - 119.) / 121.)
            .collect::<Vec<_>>();
        let plan = F32PackedB::new(&b, n, k);
        let mut expected = vec![0.; m * n];
        let mut actual = expected.clone();
        gemm_f32_nt(&a, &b, &mut expected, m, n, k);
        plan.multiply(&a, &mut actual, m);
        assert_eq!(actual, expected, "{m}x{n}x{k}");
    }
}

fn bounded_spatial_convolution(
    a: &[f32],
    ic: usize,
    h: usize,
    wi: usize,
    kh: usize,
    kw: usize,
    sy: usize,
    sx: usize,
    pt: usize,
    pl: usize,
    oh: usize,
    ow: usize,
    oc: usize,
    packed: &apeiron::crt_complex::gemm_i8::F32PackedB,
    policy: apeiron::crt_complex::gemm_i8::F32GemmPolicy,
    z: &mut [f32],
    bias: impl Fn(usize) -> f32,
    panel_cap: usize,
) -> Res<(f64, f64, f64)> {
    let m = oh.checked_mul(ow).ok_or("tiled convolution output")?;
    let k = ic
        .checked_mul(kh)
        .and_then(|x| x.checked_mul(kw))
        .ok_or("tiled convolution kernel")?;
    if k == 0 || z.len() != m.checked_mul(oc).ok_or("tiled convolution output")? {
        return Err("tiled convolution extent".into());
    }
    // divisible by the packed kernel's six rows; avoid introducing a whole tiny serial tail.
    let tile = (panel_cap / k / 6) * 6;
    if tile < 12 {
        return Err("tiled convolution panel budget".into());
    }
    let mut first = 0;
    let (mut ps, mut gs, mut ls) = (0., 0., 0.);
    while first < m {
        let mut rows = (m - first).min(tile);
        if rows < m - first && m - first - rows < 4 {
            rows -= 6;
        }
        let t = Instant::now();
        let mut panel = vec![0f32; rows * k];
        for (local, r) in panel.chunks_exact_mut(k).enumerate() {
            let pos = first + local;
            let (y, x) = (pos / ow, pos % ow);
            let x0 = x * sx;
            let begin = pl.saturating_sub(x0).min(kw);
            let end = (wi + pl).saturating_sub(x0).min(kw);
            if end <= begin {
                continue;
            }
            let px = x0 + begin - pl;
            let len = end - begin;
            for c in 0..ic {
                for dy in 0..kh {
                    let yy = (y * sy + dy).wrapping_sub(pt);
                    if yy >= h {
                        continue;
                    }
                    let di = (c * kh + dy) * kw + begin;
                    let si = (c * h + yy) * wi + px;
                    r[di..di + len].copy_from_slice(&a[si..si + len]);
                }
            }
        }
        ps += t.elapsed().as_secs_f64();
        let mut tmp = vec![0f32; rows * oc];
        let t = Instant::now();
        packed.multiply_with_policy(&panel, &mut tmp, rows, policy);
        gs += t.elapsed().as_secs_f64();
        let t = Instant::now();
        for j0 in (0..oc).step_by(32) {
            for i0 in (0..rows).step_by(32) {
                for j in j0..(j0 + 32).min(oc) {
                    let b = bias(j);
                    for i in i0..(i0 + 32).min(rows) {
                        z[j * m + first + i] = tmp[i * oc + j] + b;
                    }
                }
            }
        }
        ls += t.elapsed().as_secs_f64();
        first += rows;
    }
    Ok((ps, gs, ls))
}
#[cfg(test)]
#[test]
fn forced_spatial_tiles_match_full_exact() {
    use apeiron::crt_complex::gemm_i8::{F32GemmPolicy, F32PackedB};
    for (ic, h, w, kh, kw, sy, sx, pt, pl, pb, pr, oc) in [
        (7, 9, 11, 3, 3, 1, 1, 1, 1, 1, 1, 13),
        (5, 17, 23, 2, 4, 2, 2, 0, 3, 1, 2, 17),
        (33, 11, 13, 3, 3, 1, 1, 1, 1, 1, 1, 32),
    ] {
        let (oh, ow) = ((h + pt + pb - kh) / sy + 1, (w + pl + pr - kw) / sx + 1);
        let m = oh * ow;
        let k = ic * kh * kw;
        let source = (0..ic * h * w)
            .map(|i| ((i * 137 % 251) as f32 - 125.) / 127.)
            .collect::<Vec<_>>();
        let filters = (0..oc * k)
            .map(|i| ((i * 113 % 239) as f32 - 119.) / 121.)
            .collect::<Vec<_>>();
        let plan = F32PackedB::new(&filters, oc, k);
        let policy = F32GemmPolicy {
            threads: 1,
            avx512: false,
        };
        let panel = panel_exact(&source, ic, h, w, kh, kw, sy, sx, pt, pl, pb, pr, oh, ow);
        let mut full = vec![0.; m * oc];
        plan.multiply_with_policy(&panel, &mut full, m, policy);
        let mut expected = vec![0.; m * oc];
        for i in 0..m {
            for j in 0..oc {
                expected[j * m + i] = full[i * oc + j] + (j as f32 / 7.);
            }
        }
        let mut tiled = vec![0.; m * oc];
        bounded_spatial_convolution(
            &source,
            ic,
            h,
            w,
            kh,
            kw,
            sy,
            sx,
            pt,
            pl,
            oh,
            ow,
            oc,
            &plan,
            policy,
            &mut tiled,
            |j| j as f32 / 7.,
            k * 18,
        )
        .unwrap();
        assert!(
            expected
                .iter()
                .zip(&tiled)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "{m} {k} {oc}"
        );
    }
}
fn panel_exact(
    a: &[f32],
    ic: usize,
    h: usize,
    wi: usize,
    kh: usize,
    kw: usize,
    sy: usize,
    sx: usize,
    pt: usize,
    pl: usize,
    pb: usize,
    pr: usize,
    oh: usize,
    ow: usize,
) -> Vec<f32> {
    let k = ic * kh * kw;
    let mut panel = vec![0f32; oh * ow * k];
    if kh == 1 && kw == 1 && sy == 1 && sx == 1 && pt == 0 && pl == 0 && pb == 0 && pr == 0 {
        // tiled NCHW→spatial-major exact bit-preserving gather
        for y0 in (0..oh * ow).step_by(32) {
            for c0 in (0..ic).step_by(32) {
                for c in c0..(c0 + 32).min(ic) {
                    for y in y0..(y0 + 32).min(oh * ow) {
                        panel[y * ic + c] = a[c * oh * ow + y];
                    }
                }
            }
        }
    } else {
        for y in 0..oh {
            for x in 0..ow {
                let r = &mut panel[(y * ow + x) * k..(y * ow + x + 1) * k];
                let x0 = x * sx;
                let start = pl.saturating_sub(x0).min(kw);
                let end = (wi + pl).saturating_sub(x0).min(kw);
                if end <= start {
                    continue;
                }
                let first = x0 + start - pl;
                let len = end - start;
                for c in 0..ic {
                    for dy in 0..kh {
                        let yy = (y * sy + dy).wrapping_sub(pt);
                        if yy >= h {
                            continue;
                        }
                        let i = (c * kh + dy) * kw + start;
                        let j = (c * h + yy) * wi + first;
                        r[i..i + len].copy_from_slice(&a[j..j + len])
                    }
                }
            }
        }
    }
    panel
}

#[cfg(test)]
#[test]
fn layout_panel_random_oracle() {
    let mut seed = 1983u64;
    let mut next = |n| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 32) as usize) % n
    };
    for _ in 0..1500 {
        let (ic, h, w, kh, kw, sy, sx, pt, pl, pb, pr) = (
            1 + next(40),
            1 + next(19),
            1 + next(37),
            1 + next(5),
            1 + next(5),
            1 + next(3),
            1 + next(3),
            next(4),
            next(4),
            next(4),
            next(4),
        );
        if h + pt + pb < kh || w + pl + pr < kw {
            continue;
        }
        let (oh, ow) = ((h + pt + pb - kh) / sy + 1, (w + pl + pr - kw) / sx + 1);
        let a = (0..ic * h * w)
            .map(|i| f32::from_bits((i as u32) | 0x3f000000))
            .collect::<Vec<_>>();
        let actual = panel_exact(&a, ic, h, w, kh, kw, sy, sx, pt, pl, pb, pr, oh, ow);
        let mut expected = Vec::new();
        for y in 0..oh {
            for x in 0..ow {
                for c in 0..ic {
                    for dy in 0..kh {
                        for dx in 0..kw {
                            let yy = (y * sy + dy).wrapping_sub(pt);
                            let xx = (x * sx + dx).wrapping_sub(pl);
                            expected.push(if yy < h && xx < w {
                                a[(c * h + yy) * w + xx]
                            } else {
                                0.
                            });
                        }
                    }
                }
            }
        }
        assert_eq!(actual, expected);
    }
}

#[cfg(test)]
#[test]
fn direct_kn_plan_matches_nt() {
    use apeiron::crt_complex::gemm_i8::{gemm_f32_nt, F32PackedB};
    for (m, n, k) in [
        (1, 17, 31),
        (3, 33, 17),
        (4, 131, 259),
        (24, 125, 253),
        (47, 130, 267),
        (103, 129, 521),
    ] {
        let a = (0..m * k)
            .map(|i| ((i * 137 % 251) as f32 - 125.) / 127.)
            .collect::<Vec<_>>();
        let b = (0..n * k)
            .map(|i| ((i * 113 % 239) as f32 - 119.) / 121.)
            .collect::<Vec<_>>();
        let kn = (0..n * k)
            .map(|i| b[(i % n) * k + i / n])
            .collect::<Vec<_>>();
        let plan = F32PackedB::from_kn(&kn, n, k);
        let mut expected = vec![0.; m * n];
        let mut actual = expected.clone();
        gemm_f32_nt(&a, &b, &mut expected, m, n, k);
        plan.multiply(&a, &mut actual, m);
        for (x, y) in expected.iter().zip(&actual) {
            assert!((x - y).abs() < 0.0001, "{m}x{n}x{k}: {x} vs {y}")
        }
    }
}

include!("native_abi.rs");

#[cfg(test)]
#[test]
fn opset14_axes_tensor_matches_attribute_and_refuses_ambiguity() {
    let a = V::new(vec![1, 3, 1], vec![0.; 3]).unwrap();
    let t = V::new_i(vec![2], vec![0, -1]).unwrap();
    let n = Node {
        name: "s",
        op: "Squeeze",
        domain: "",
        inputs: vec!["x", "a"],
        outputs: vec!["y"],
        attrs: BTreeMap::new(),
    };
    assert_eq!(
        norm_axes(&axis_arg(&n, &[&a, &t], true).unwrap().unwrap(), 3).unwrap(),
        vec![0, 2]
    );
    assert!(norm_axes(&[0, -3], 3).is_err());
    assert!(norm_axes(&[3], 3).is_err());
    let old = Node {
        name: "s",
        op: "Squeeze",
        domain: "",
        inputs: vec!["x"],
        outputs: vec!["y"],
        attrs: BTreeMap::from([("axes", Attr::Ints(vec![0, -1]))]),
    };
    assert_eq!(
        axis_arg(&old, &[&a], true).unwrap(),
        axis_arg(&n, &[&a, &t], true).unwrap()
    );
    assert!(axis_arg(&old, &[&a, &t], true).is_err());
    assert!(axis_arg(&n, &[&a], false).is_err());
    assert_eq!(axis_arg(&n, &[&a], true).unwrap(), None);
}

#[cfg(test)]
#[test]
fn legacy_constants_signed_identity_and_slice() {
    let raw = [0xff, 0xff, 0xff, 0xff, 2, 0, 0, 0];
    let c = Node {
        name: "const",
        op: "Constant",
        domain: "",
        inputs: vec![],
        outputs: vec!["c"],
        attrs: BTreeMap::from([(
            "value",
            Attr::Tensor(Tensor {
                name: "",
                dims: vec![2],
                ty: 6,
                raw: &raw,
                count: 2,
            }),
        )]),
    };
    let identity = Node {
        name: "copy",
        op: "Identity",
        domain: "",
        inputs: vec!["c"],
        outputs: vec!["d"],
        attrs: BTreeMap::new(),
    };
    let g = Graph {
        tensors: BTreeMap::new(),
        nodes: vec![c, identity],
        inputs: vec![("x", vec!["1".into()], 7)],
        outputs: vec![("d", vec!["2".into()], 7)],
        opset: 7,
        ir: 3,
    };
    let e = Executor::new(&g).unwrap();
    assert_eq!(e.weights["c"].ints().unwrap(), &[-1, 2]);
    assert!(Arc::ptr_eq(
        e.weights["c"].i.as_ref().unwrap(),
        e.weights["d"].i.as_ref().unwrap()
    ));
    let y = e
        .run(
            V::new_i(vec![1], vec![0]).unwrap(),
            false,
            true,
            false,
            false,
        )
        .unwrap();
    assert_eq!(y.ints().unwrap(), &[-1, 2]);
    let slice = Node {
        name: "slice",
        op: "Slice",
        domain: "",
        inputs: vec!["x"],
        outputs: vec!["y"],
        attrs: BTreeMap::from([
            ("starts", Attr::Ints(vec![1])),
            ("ends", Attr::Ints(vec![3])),
            ("axes", Attr::Ints(vec![0])),
        ]),
    };
    let g = Graph {
        tensors: BTreeMap::new(),
        nodes: vec![slice],
        inputs: vec![("x", vec!["4".into()], 7)],
        outputs: vec![("y", vec!["2".into()], 7)],
        opset: 7,
        ir: 3,
    };
    let y = Executor::new(&g)
        .unwrap()
        .run(
            V::new_i(vec![4], vec![9, -4, 7, 11]).unwrap(),
            false,
            true,
            false,
            false,
        )
        .unwrap();
    assert_eq!(y.ints().unwrap(), &[-4, 7]);
}

#[cfg(test)]
#[test]
fn average_pool_omitted_ceil_is_exact_floor() {
    let n = Node {
        name: "pool",
        op: "AveragePool",
        domain: "",
        inputs: vec!["x"],
        outputs: vec!["y"],
        attrs: BTreeMap::from([
            ("count_include_pad", Attr::Int(0)),
            ("kernel_shape", Attr::Ints(vec![2, 2])),
            ("pads", Attr::Ints(vec![0, 0, 0, 0])),
            ("strides", Attr::Ints(vec![2, 2])),
        ]),
    };
    let a = V::new(vec![1, 1, 3, 3], (0..9).map(|x| x as f32).collect()).unwrap();
    let y = pool(&a, &n).unwrap();
    assert_eq!(y.dims, [1, 1, 1, 1]);
    assert_eq!(&*y.x, &[2.]);
}

#[cfg(test)]
mod affine_exact_tests {
    use super::*;
    fn scalar(v: f32) -> V {
        V::new(vec![1], vec![v]).unwrap()
    }
    #[test]
    fn affine_matches_unfused_bits_for_channel_and_scalar_bias() {
        let a = V::new(
            vec![1, 3, 2, 4],
            (0..24).map(|i| ((i * 73 % 47) as f32 - 23.) / 7.).collect(),
        )
        .unwrap();
        for b in [
            scalar(-0.),
            V::new(vec![1, 3, 1, 1], vec![0.5, -0., -0.25]).unwrap(),
        ] {
            for (s1, b1, alpha, beta, s2, b2) in [
                (1.1, -0.22, 0.16666667, 0.5, 0.75, -0.),
                (-1., 0., 0.25, 0.7, -0., 0.1),
                (0., -0., 0.16666667, 0.5, 1., 0.),
            ] {
                let y = binary(&a, &b, |x, y| x + y).unwrap();
                let y = binary(&scalar(s1), &y, |x, y| x * y).unwrap();
                let y = binary(&y, &scalar(b1), |x, y| x + y).unwrap();
                let h = unary(&y, |x| (alpha * x + beta).clamp(0., 1.)).unwrap();
                let y = binary(&h, &y, |x, y| x * y).unwrap();
                let y = binary(&scalar(s2), &y, |x, y| x * y).unwrap();
                let y = binary(&y, &scalar(b2), |x, y| x + y).unwrap();
                let got = affine_hswish_kernel(&a, &b, s1, b1, alpha, beta, s2, b2)
                    .unwrap()
                    .unwrap();
                assert_eq!(got.dims, y.dims);
                assert_eq!(
                    got.x.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                    y.x.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
                );
            }
        }
    }
    #[test]
    fn affine_refuses_intermediate_nonfinite_and_unsupported_shapes() {
        let a = V::new(vec![1, 1, 1, 2], vec![f32::MAX, 1.]).unwrap();
        assert!(
            affine_hswish_kernel(&a, &scalar(0.), 2., 0., 0.16666667, 0.5, 0., 0.)
                .unwrap()
                .is_none()
        );
        assert!(binary(&scalar(2.), &a, |x, y| x * y).is_err());
        let unit = V::new(vec![1, 1, 1, 1], vec![1.]).unwrap();
        assert!(
            affine_hswish_kernel(&unit, &scalar(0.), 1., 0., 0.16666667, 0.5, 1., 0.)
                .unwrap()
                .is_none()
        );
        let wrong = V::new(vec![2], vec![1., 2.]).unwrap();
        assert!(
            affine_hswish_kernel(&a, &wrong, 1., 0., 0.16666667, 0.5, 1., 0.)
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn graph_fanout_and_operand_mutations_refuse_fusion() {
        let names = [
            ("Add", vec!["x", "bias"], "o0"),
            ("Identity", vec!["o0"], "o1"),
            ("Mul", vec!["s1", "o1"], "o2"),
            ("Identity", vec!["o2"], "o3"),
            ("Add", vec!["o3", "b1"], "o4"),
            ("Identity", vec!["o4"], "o5"),
            ("HardSigmoid", vec!["o5"], "o6"),
            ("Mul", vec!["o6", "o5"], "o7"),
            ("Mul", vec!["s2", "o7"], "o8"),
            ("Identity", vec!["o8"], "o9"),
            ("Add", vec!["o9", "b2"], "o10"),
            ("Identity", vec!["o10"], "o11"),
        ];
        let mut nodes: Vec<_> = names
            .into_iter()
            .enumerate()
            .map(|(i, (op, inputs, out))| Node {
                name: "",
                op,
                domain: "",
                inputs,
                outputs: vec![out],
                attrs: if i == 6 {
                    BTreeMap::from([
                        ("alpha", Attr::Float(0.16666667)),
                        ("beta", Attr::Float(0.5)),
                    ])
                } else {
                    BTreeMap::new()
                },
            })
            .collect();
        let mut uses = BTreeMap::new();
        for n in &nodes {
            for &i in &n.inputs {
                *uses.entry(i).or_insert(0) += 1;
            }
        }
        let vals = BTreeMap::new();
        assert!(affine_hswish_shape(&nodes, &uses, &vals));
        uses.insert("o5", 3);
        assert!(!affine_hswish_shape(&nodes, &uses, &vals));
        uses.insert("o5", 2);
        nodes[7].inputs.swap(0, 1);
        assert!(!affine_hswish_shape(&nodes, &uses, &vals));
    }
}

#[cfg(test)]
mod lazy_weight_tests {
    use super::*;
    #[test]
    fn alternative_weight_is_not_allocated_until_diagnostic_use() {
        for vals in [
            vec![0., -0., 1., -1., 0.03125],
            vec![f32::MIN_POSITIVE, f32::from_bits(1), -f32::from_bits(1)],
            vec![f32::MAX, -f32::MAX, 1.0],
            vec![],
        ] {
            let v = V::new(vec![vals.len()], vals).unwrap();
            let l = LazyQWeight::admit(&v).unwrap();
            assert!(l.resolved.get().is_none());
            assert!(Arc::ptr_eq(&l.source, &v.x));
            let (q, s) = q32(v.floats().unwrap()).unwrap();
            let z = l.resolve();
            assert_eq!(z.s.to_bits(), s.to_bits());
            assert_eq!(z.q, q);
            assert!(std::ptr::eq(z, l.resolve()));
        }
        let v = V::new_i(vec![1], vec![1]).unwrap();
        assert!(LazyQWeight::admit(&v).is_err());
    }
    #[test]
    fn packed_constant_transpose_is_identical_to_original() {
        let w = vec![1., 2., 3., 4., 5., 6.];
        let (k, cols) = (2, 3);
        let bt = (0..cols * k)
            .map(|i| w[(i % k) * cols + i / k])
            .collect::<Vec<_>>();
        let plan = apeiron::crt_complex::gemm_i8::F32PackedB::new(&bt, cols, k);
        let a = [7., 8.];
        let mut y = [0.; 3];
        plan.multiply(&a, &mut y, 1);
        assert_eq!(y, [39., 54., 69.]);
    }
}
