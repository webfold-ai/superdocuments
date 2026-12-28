// Pinned detector operator closure and borrowed-raster line ABI, no filesystem hot path.
fn nearest_resize(a: &V, roi: &V, scales: &V, n: &Node) -> Res<V> {
    if a.dims.len() != 4
        || roi.len() != 0
        || scales.len() != 4
        || !matches!(n.attrs.get("mode"), Some(Attr::String("nearest")))
        || !matches!(
            n.attrs.get("coordinate_transformation_mode"),
            Some(Attr::String("asymmetric"))
        )
        || !matches!(n.attrs.get("nearest_mode"), Some(Attr::String("floor")))
    {
        return Err("resize source".into());
    }
    let s = scales.floats()?;
    if s[0] != 1. || s[1] != 1. || !matches!(s[2], 2. | 4. | 8.) || !matches!(s[3], 2. | 4. | 8.) {
        return Err("resize scale".into());
    }
    let (h, w) = (a.dims[2], a.dims[3]);
    let (sy, sx) = (s[2] as usize, s[3] as usize);
    let (oh, ow) = (h * sy, w * sx);
    let mut z = Vec::with_capacity(product(&[a.dims[0], a.dims[1], oh, ow])?);
    for p in a.floats()?.chunks_exact(h * w) {
        for y in 0..oh {
            for x in 0..ow {
                z.push(p[(y / sy) * w + x / sx]);
            }
        }
    }
    V::new(vec![a.dims[0], a.dims[1], oh, ow], z)
}
fn global_average(a: &V) -> Res<V> {
    if a.dims.len() != 4 {
        return Err("global average rank".into());
    }
    let hw = product(&a.dims[2..])?;
    if hw == 0 {
        return Err("global average size".into());
    }
    V::new(
        vec![a.dims[0], a.dims[1], 1, 1],
        a.floats()?
            .chunks_exact(hw)
            .map(|p| (p.iter().map(|&x| x as f64).sum::<f64>() / hw as f64) as f32)
            .collect(),
    )
}
fn transpose_conv(a: &V, w: &V, n: &Node, fast: bool) -> Res<V> {
    if a.dims.len() != 4
        || a.dims[0] != 1
        || w.dims.len() != 4
        || w.dims[0] != a.dims[1]
        || w.dims[2..] != [2, 2]
        || ais(n, "dilations")? != [1, 1]
        || ais(n, "kernel_shape")? != [2, 2]
        || ais(n, "strides")? != [2, 2]
        || ais(n, "pads")? != [0, 0, 0, 0]
        || ai(n, "group")? != 1
    {
        return Err("deconv source".into());
    }
    let (ic, h, wi, oc) = (a.dims[1], a.dims[2], a.dims[3], w.dims[1]);
    let (oh, ow) = (h * 2, wi * 2);
    let mut z = vec![0.; product(&[1, oc, oh, ow])?];
    a.floats()?;
    w.floats()?;
    // Nonoverlapping stride-2 kernel-2 transposed convolution is a per-pixel
    // channel contraction followed by exact 2x2 spatial permutation.
    if fast {
        let mut panel = vec![0.; product(&[h * wi, ic])?];
        for (p, r) in panel.chunks_exact_mut(ic).enumerate() {
            for c in 0..ic {
                r[c] = a.x[c * h * wi + p];
            }
        }
        let mut filter = vec![0.; product(&[oc * 4, ic])?];
        for (j, r) in filter.chunks_exact_mut(ic).enumerate() {
            for c in 0..ic {
                r[c] = w.x[c * oc * 4 + j];
            }
        }
        let mut tmp = vec![0.; z.len()];
        apeiron::crt_complex::gemm_i8::gemm_f32_nt(&panel, &filter, &mut tmp, h * wi, oc * 4, ic);
        for p in 0..h * wi {
            for j in 0..oc * 4 {
                let (o, k) = (j / 4, j % 4);
                z[(o * oh + p / wi * 2 + k / 2) * ow + p % wi * 2 + k % 2] = tmp[p * oc * 4 + j];
            }
        }
    } else {
        for o in 0..oc {
            for y in 0..h {
                for x in 0..wi {
                    for k in 0..4 {
                        let mut sum = 0.;
                        for i in 0..ic {
                            sum +=
                                a.x[(i * h + y) * wi + x] as f64 * w.x[(i * oc + o) * 4 + k] as f64;
                        }
                        z[(o * oh + y * 2 + k / 2) * ow + x * 2 + k % 2] = sum as f32;
                    }
                }
            }
        }
    }
    V::new(vec![1, oc, oh, ow], z)
}

pub struct AdmittedModel<'a> {
    graph: Graph<'a>,
    identity: &'static str,
    kind: ModelKind,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ModelKind {
    TinyDetector,
    MediumDetector,
    SmallDetector,
    KoreanRecognizer,
    CyrillicRecognizer,
    DevanagariRecognizer,
    TinyRecognizer,
    SmallRecognizer,
    MediumRecognizer,
    QotaRecognizer,
}
impl<'a> AdmittedModel<'a> {
    pub fn admit(bytes: &'a [u8], kind: ModelKind) -> Res<Self> {
        let id = match kind {
            ModelKind::SmallDetector => {
                "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e"
            }
            ModelKind::KoreanRecognizer => {
                "92f0b7785e64fc9090106a241cf4c1eb97472824558272751b88a2a4476d3a08"
            }
            ModelKind::CyrillicRecognizer => {
                "5371ee1ddaa7983cc62d0818d99e982b6804638c85e4f960d59a574094e172e5"
            }
            ModelKind::DevanagariRecognizer => {
                "cb789212ce96c69d3e74728ae4309d179281d68cb3945d0616b67cafab41c986"
            }
            ModelKind::MediumDetector => {
                "eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1"
            }
            ModelKind::MediumRecognizer => {
                "9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba"
            }
            ModelKind::TinyDetector => {
                "193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8"
            }
            ModelKind::TinyRecognizer => {
                "9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6"
            }
            ModelKind::SmallRecognizer => {
                "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634"
            }
            ModelKind::QotaRecognizer => {
                "27ccd15d20a753652273a49e36b75530477687738dd503edce5f4e2b819a4d36"
            }
        };
        if admit_source_bytes(bytes).as_deref() != Ok(id) {
            return Err("model identity".into());
        }
        let graph = graph(bytes)?;
        if !matches!(
            kind,
            ModelKind::TinyDetector | ModelKind::SmallDetector | ModelKind::MediumDetector
        ) {
            let last = graph.nodes.last().ok_or("recognizer graph empty")?;
            if graph.outputs.len() != 1
                || graph.outputs[0].1.len() != 3
                || last.op != "Softmax"
                || last.outputs.as_slice() != [graph.outputs[0].0]
                || ai(last, "axis")? != 2
            {
                return Err("recognizer CTC graph contract".into());
            }
        }
        Ok(Self {
            graph,
            identity: id,
            kind,
        })
    }
    pub fn kind(&self) -> ModelKind {
        self.kind
    }
    /// Select an exact explicitly supplied detector; no default model routing.
    pub fn admit_detector(bytes: &'a [u8]) -> Res<Self> {
        let kind = match admit_source_bytes(bytes)?.as_str() {
            "193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8" => {
                ModelKind::TinyDetector
            }
            "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e" => {
                ModelKind::SmallDetector
            }
            "eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1" => {
                ModelKind::MediumDetector
            }
            _ => return Err("detector identity".into()),
        };
        Self::admit(bytes, kind)
    }
    pub fn admit_recognizer(bytes: &'a [u8]) -> Res<Self> {
        let kind = match admit_source_bytes(bytes)?.as_str() {
            "92f0b7785e64fc9090106a241cf4c1eb97472824558272751b88a2a4476d3a08" => {
                ModelKind::KoreanRecognizer
            }
            "5371ee1ddaa7983cc62d0818d99e982b6804638c85e4f960d59a574094e172e5" => {
                ModelKind::CyrillicRecognizer
            }
            "cb789212ce96c69d3e74728ae4309d179281d68cb3945d0616b67cafab41c986" => {
                ModelKind::DevanagariRecognizer
            }
            "9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba" => {
                ModelKind::MediumRecognizer
            }
            "9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6" => {
                ModelKind::TinyRecognizer
            }
            "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634" => {
                ModelKind::SmallRecognizer
            }
            "27ccd15d20a753652273a49e36b75530477687738dd503edce5f4e2b819a4d36" => {
                ModelKind::QotaRecognizer
            }
            _ => return Err("recognizer identity".into()),
        };
        Self::admit(bytes, kind)
    }
    pub fn prepare(&'a self) -> Res<PreparedModel<'a>> {
        Ok(PreparedModel {
            ex: Executor::new(&self.graph)?,
            identity: self.identity,
            kind: self.kind,
        })
    }
}
pub struct PinnedDictionary {
    labels: Vec<String>,
    identity: &'static str,
    kind: ModelKind,
}
impl PinnedDictionary {
    pub fn admit(bytes: &[u8], kind: ModelKind) -> Res<Self> {
        let (identity, count) = match kind {
            ModelKind::TinyRecognizer => (
                "66170210bad538e83fff3c4a3867e547d6bf20b50d64b20347c4b913f3034ea1",
                6906,
            ),
            ModelKind::SmallRecognizer => (
                "ab078671bb49f06228eadccd34f1bb501e157f7a047095ffb943ba81512c77d1",
                18710,
            ),
            ModelKind::KoreanRecognizer => (
                "f757fa1c40e99edcf27e9cce879b93eb2a51fa46f5ef39095689b8c37dd75998",
                11947,
            ),
            ModelKind::CyrillicRecognizer => (
                "5c76cc91fa98410178a09f498db10050d0ec1634a660053d3005ab7be581f501",
                852,
            ),
            ModelKind::DevanagariRecognizer => (
                "9bd172dd26440c8ce94d1cde5d5baea6aefdc7cf3c5c8492e0beedef656d4e54",
                570,
            ),
            ModelKind::MediumRecognizer => (
                "991b700facf5b50a7de193468207d5f4255b538dde0d312ae3b7c7a9b6873129",
                18710,
            ),
            ModelKind::QotaRecognizer => (
                "fffcd60e1d556f2529efeb026797bbea269951c0f633812852c2aa33aa42e460",
                30246,
            ),
            _ => return Err("dictionary model kind".into()),
        };
        if bytes.len() > 1_000_000 || hex(sha256(bytes)) != identity {
            return Err("dictionary identity".into());
        }
        let raw = std::str::from_utf8(bytes).map_err(|_| "dictionary UTF8")?;
        let labels = if kind == ModelKind::QotaRecognizer {
            parse_qota_dictionary(raw)?
        } else {
            parse_dictionary(raw)?
        };
        if labels.len() != count {
            return Err("dictionary count".into());
        }
        Ok(Self {
            labels,
            identity,
            kind,
        })
    }
    pub fn identity(&self) -> &str {
        self.identity
    }
}
pub struct PreparedModel<'a> {
    ex: Executor<'a>,
    identity: &'static str,
    kind: ModelKind,
}
impl PreparedModel<'_> {
    pub fn identity(&self) -> &str {
        self.identity
    }
    pub fn detector_map(&self, input: Vec<f32>, h: usize, w: usize, fast: bool) -> Res<Vec<f32>> {
        if !matches!(
            self.kind,
            ModelKind::TinyDetector | ModelKind::SmallDetector | ModelKind::MediumDetector
        ) || h < 32
            || w < 32
            || h % 32 != 0
            || w % 32 != 0
            || h.checked_mul(w).is_none_or(|n| n > 2_000_000)
        {
            return Err("detector shape/kind".into());
        }
        let y = self
            .ex
            .run(V::new(vec![1, 3, h, w], input)?, !fast, fast, false, false)?;
        if y.dims != [1, 1, h, w] {
            return Err(format!("det output {:?}", y.dims));
        }
        Ok(y.x.as_ref().clone())
    }
    pub fn recognize_rows<'r>(
        &self,
        rows: impl Iterator<Item = &'r [u8]>,
        w: usize,
        h: usize,
        channels: u8,
        dict: &PinnedDictionary,
        max_bytes: usize,
    ) -> Res<String> {
        if matches!(
            self.kind,
            ModelKind::TinyDetector | ModelKind::SmallDetector | ModelKind::MediumDetector
        ) || dict.kind != self.kind
        {
            return Err("recognizer kind/dictionary".into());
        }
        let (width, input) = recognition_input(rows, w, h, channels)?;
        let y = self.ex.run(
            V::new(vec![1, 3, 48, width], input)?,
            false,
            true,
            false,
            true,
        )?;
        if y.dims.len() != 3 || y.dims[0] != 1 || y.dims[2] != dict.labels.len() {
            return Err("dictionary shape".into());
        }
        let chars = ctc(&pred_logits_checked(&y).0);
        let mut text = String::new();
        for i in chars {
            let s = &dict.labels[i];
            if text
                .len()
                .checked_add(s.len())
                .filter(|n| *n <= max_bytes)
                .is_none()
            {
                return Err("line output budget".into());
            }
            text.push_str(s)
        }
        Ok(text)
    }
}
pub fn recognition_input<'r>(
    rows: impl Iterator<Item = &'r [u8]>,
    w: usize,
    h: usize,
    channels: u8,
) -> Res<(usize, Vec<f32>)> {
    if w == 0 || h == 0 || w > 8192 || h > 1024 || !matches!(channels, 1 | 3) {
        return Err("line bounds".into());
    }
    let p = rows.take(h + 1).collect::<Vec<_>>();
    if p.len() != h || p.iter().any(|r| r.len() != w * channels as usize) {
        return Err("line stride".into());
    }
    let rw = ((48 * w + h - 1) / h).max(1);
    if rw > 3200 {
        return Err("line width".into());
    }
    let width = rw.max(320);
    let mut data = vec![0.; 3 * 48 * width];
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
            for c in 0..3 {
                let ch = if channels == 1 { 0 } else { 2 - c };
                let get = |y: usize, x: usize| p[y][x * channels as usize + ch] as f64;
                let a = (1. - fy) * ((1. - fx) * get(y0, x0) + fx * get(y0, x1))
                    + fy * ((1. - fx) * get(y1, x0) + fx * get(y1, x1));
                data[c * 48 * width + y * width + x] = (a.round() / 127.5 - 1.) as f32;
            }
        }
    }
    Ok((width, data))
}
#[cfg(test)]
mod native_abi_tests {
    use super::*;
    #[test]
    fn row_resize_rgb_bgr_and_pad_exact() {
        let row = [0, 127, 255];
        let (w, v) = recognition_input(std::iter::once(row.as_slice()), 1, 1, 3).unwrap();
        assert_eq!(w, 320);
        assert_eq!(v[0], 1.);
        assert_eq!(v[48 * 320], (127.0f64 / 127.5 - 1.0) as f32);
        assert_eq!(v[2 * 48 * 320], -1.);
        assert_eq!(v[48], 0.);
        assert!(recognition_input(std::iter::once(row.as_slice()), 2, 1, 3).is_err());
    }
    #[test]
    fn exact_new_model_kinds_refuse_mismatch() {
        for kind in [
            ModelKind::SmallDetector,
            ModelKind::MediumDetector,
            ModelKind::MediumRecognizer,
            ModelKind::KoreanRecognizer,
            ModelKind::CyrillicRecognizer,
            ModelKind::DevanagariRecognizer,
        ] {
            assert!(AdmittedModel::admit(b"forgery", kind).is_err());
            assert!(PinnedDictionary::admit(b"forgery", kind).is_err());
        }
    }
    #[test]
    fn pinned_dictionary_rejects_forgery() {
        assert!(PinnedDictionary::admit(b"forgery", ModelKind::TinyRecognizer).is_err());
        assert!(PinnedDictionary::admit(b"forgery", ModelKind::TinyDetector).is_err());
        assert!(PinnedDictionary::admit(b"forgery", ModelKind::QotaRecognizer).is_err());
        assert!(AdmittedModel::admit_recognizer(b"forgery").is_err());
        assert!(AdmittedModel::admit_detector(b"forgery").is_err());
    }
    #[test]
    fn resize_and_global_average_exact() {
        let a = V::new(vec![1, 1, 2, 2], vec![1., 2., 3., 4.]).unwrap();
        let roi = V::new(vec![0], vec![]).unwrap();
        let scales = V::new(vec![4], vec![1., 1., 2., 2.]).unwrap();
        let n = Node {
            name: "resize",
            op: "Resize",
            domain: "",
            inputs: vec![],
            outputs: vec![],
            attrs: BTreeMap::from([
                ("mode", Attr::String("nearest")),
                ("nearest_mode", Attr::String("floor")),
                ("coordinate_transformation_mode", Attr::String("asymmetric")),
            ]),
        };
        let z = nearest_resize(&a, &roi, &scales, &n).unwrap();
        assert_eq!(z.dims, [1, 1, 4, 4]);
        assert_eq!(
            *z.x,
            vec![1., 1., 2., 2., 1., 1., 2., 2., 3., 3., 4., 4., 3., 3., 4., 4.]
        );
        assert_eq!(*global_average(&a).unwrap().x, vec![2.5]);
    }
    #[test]
    fn transpose_convolution_scalar_and_apeiron_parity() {
        let a = V::new(vec![1, 2, 1, 2], vec![1., 2., 3., 4.]).unwrap();
        let w = V::new(vec![2, 1, 2, 2], vec![1., 2., 3., 4., 10., 20., 30., 40.]).unwrap();
        let n = Node {
            name: "deconv",
            op: "ConvTranspose",
            domain: "",
            inputs: vec![],
            outputs: vec![],
            attrs: BTreeMap::from([
                ("dilations", Attr::Ints(vec![1, 1])),
                ("kernel_shape", Attr::Ints(vec![2, 2])),
                ("strides", Attr::Ints(vec![2, 2])),
                ("pads", Attr::Ints(vec![0, 0, 0, 0])),
                ("group", Attr::Int(1)),
            ]),
        };
        let s = transpose_conv(&a, &w, &n, false).unwrap();
        let x = transpose_conv(&a, &w, &n, true).unwrap();
        assert_eq!(*s.x, vec![31., 62., 42., 84., 93., 124., 126., 168.]);
        assert_eq!(*s.x, *x.x);
    }
}
