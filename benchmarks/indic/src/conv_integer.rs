// Pinned ONNX graph missing CPU U8 x I8 ConvInteger. Native checked reference.
use ort::{
    operator::{
        Operator, OperatorDomain,
        io::{OperatorInput, OperatorOutput},
        kernel::{Kernel, KernelAttributes, KernelContext},
    },
    tensor::TensorElementType as E,
};
pub struct ConvInteger;
#[derive(Clone, Debug)]
pub struct ConvKernel {
    stride: [usize; 2],
    pad: [usize; 4],
    dilation: [usize; 2],
    group: usize,
}
fn err(s: &str) -> ort::Error {
    ort::Error::new(s)
}
impl Operator for ConvInteger {
    type Kernel = ConvKernel;
    fn name() -> &'static str {
        "ConvInteger"
    }
    fn min_version() -> i32 {
        10
    }
    fn inputs() -> Vec<OperatorInput> {
        vec![
            OperatorInput::required(E::Uint8),
            OperatorInput::required(E::Int8),
            OperatorInput::optional(E::Uint8),
            OperatorInput::optional(E::Int8),
        ]
    }
    fn outputs() -> Vec<OperatorOutput> {
        vec![OperatorOutput::required(E::Int32)]
    }
    fn create_kernel(a: &KernelAttributes) -> ort::Result<Self::Kernel> {
        eprintln!("native ConvInteger {} {:?}", a.node_name()?, a.inputs()?);
        let vec = |k: &str, default: Vec<i64>| {
            a.get::<Vec<i64>>(k)
                .unwrap_or(default)
                .into_iter()
                .map(|v| usize::try_from(v).map_err(|_| err("negative convolution extent")))
                .collect::<ort::Result<Vec<_>>>()
        };
        let stride = vec("strides", vec![1, 1])?
            .try_into()
            .map_err(|_| err("stride"))?;
        let dilation = vec("dilations", vec![1, 1])?
            .try_into()
            .map_err(|_| err("dilation"))?;
        let pad = vec("pads", vec![0, 0, 0, 0])?
            .try_into()
            .map_err(|_| err("pad"))?;
        let group =
            usize::try_from(a.get::<i64>("group").unwrap_or(1)).map_err(|_| err("group"))?;
        if a.get::<String>("auto_pad").is_some_and(|s| s != "NOTSET") {
            return Err(err("auto pad not admitted"));
        }
        Ok(ConvKernel {
            stride,
            pad,
            dilation,
            group,
        })
    }
}
fn shape(s: &[i64]) -> ort::Result<[usize; 4]> {
    let v = s
        .iter()
        .map(|&n| {
            usize::try_from(n)
                .ok()
                .filter(|&v| v > 0 && v <= 4096)
                .ok_or_else(|| err("dimension"))
        })
        .collect::<ort::Result<Vec<_>>>()?;
    v.try_into().map_err(|_| err("rank"))
}
impl ConvKernel {
    fn compute_inner(
        &self,
        xd: [usize; 4],
        wd: [usize; 4],
        x: &[u8],
        w: &[i8],
        zero_x: u8,
        zero_w: &[i8],
    ) -> ort::Result<([usize; 4], Vec<i32>)> {
        let [b, ic, h, ww] = xd;
        let [oc, c, kh, kw] = wd;
        let s = self.stride;
        let d = self.dilation;
        let p = self.pad;
        let g = self.group;
        if g == 0
            || ic % g != 0
            || oc % g != 0
            || c != ic / g
            || s.contains(&0)
            || d.contains(&0)
            || (!zero_w.is_empty() && zero_w.len() != 1 && zero_w.len() != oc)
        {
            return Err(err("conv geometry"));
        }
        let eh = (kh - 1)
            .checked_mul(d[0])
            .and_then(|v| v.checked_add(1))
            .ok_or_else(|| err("kernel"))?;
        let ew = (kw - 1)
            .checked_mul(d[1])
            .and_then(|v| v.checked_add(1))
            .ok_or_else(|| err("kernel"))?;
        let oh = h
            .checked_add(p[0])
            .and_then(|v| v.checked_add(p[2]))
            .and_then(|v| v.checked_sub(eh))
            .ok_or_else(|| err("height"))?
            / s[0]
            + 1;
        let ow = ww
            .checked_add(p[1])
            .and_then(|v| v.checked_add(p[3]))
            .and_then(|v| v.checked_sub(ew))
            .ok_or_else(|| err("width"))?
            / s[1]
            + 1;
        let len = b
            .checked_mul(oc)
            .and_then(|v| v.checked_mul(oh))
            .and_then(|v| v.checked_mul(ow))
            .filter(|&v| v < 16_000_000)
            .ok_or_else(|| err("output cap"))?;
        if x.len() != b * ic * h * ww
            || w.len() != oc * c * kh * kw
            || len.checked_mul(c * kh * kw).is_none_or(|v| v > 100_000_000)
        {
            return Err(err("tensor/MAC cap"));
        }
        let mut out = vec![0i32; len];
        for bn in 0..b {
            for o in 0..oc {
                let group = o / (oc / g);
                let wz = if zero_w.is_empty() {
                    0
                } else {
                    zero_w[if zero_w.len() == 1 { 0 } else { o }]
                };
                for y in 0..oh {
                    for z in 0..ow {
                        let mut acc = 0i64;
                        for i in 0..c {
                            for dy in 0..kh {
                                let yy = (y * s[0] + dy * d[0]).checked_sub(p[0]);
                                for dx in 0..kw {
                                    let xx = (z * s[1] + dx * d[1]).checked_sub(p[1]);
                                    if let (Some(yy), Some(xx)) = (yy, xx) {
                                        if yy < h && xx < ww {
                                            let a = i64::from(
                                                x[((bn * ic + group * c + i) * h + yy) * ww + xx],
                                            ) - i64::from(zero_x);
                                            let v = i64::from(w[((o * c + i) * kh + dy) * kw + dx])
                                                - i64::from(wz);
                                            acc += a * v
                                        }
                                    }
                                }
                            }
                        }
                        out[((bn * oc + o) * oh + y) * ow + z] =
                            i32::try_from(acc).map_err(|_| err("integer convolution overflow"))?;
                    }
                }
            }
        }
        Ok(([b, oc, oh, ow], out))
    }
}
impl Kernel for ConvKernel {
    fn compute(&mut self, ctx: &KernelContext) -> ort::Result<()> {
        let x = ctx.input(0)?.ok_or_else(|| err("missing x"))?;
        let w = ctx.input(1)?.ok_or_else(|| err("missing w"))?;
        let (xs, x) = x.try_extract_raw_tensor::<u8>()?;
        let (ws, w) = w.try_extract_raw_tensor::<i8>()?;
        let xz = ctx.input(2)?;
        let wz = ctx.input(3)?;
        let xz = if let Some(ref a) = xz {
            let (_, v) = a.try_extract_raw_tensor::<u8>()?;
            if v.len() != 1 {
                return Err(err("x zero point"));
            }
            v[0]
        } else {
            0
        };
        let wz = if let Some(ref a) = wz {
            a.try_extract_raw_tensor::<i8>()?.1
        } else {
            &[]
        };
        let (d, y) = self.compute_inner(shape(xs)?, shape(ws)?, x, w, xz, wz)?;
        let mut z = ctx
            .output(0, d.iter().map(|&x| x as i64))?
            .ok_or_else(|| err("output"))?;
        z.try_extract_raw_tensor_mut::<i32>()?.1.copy_from_slice(&y);
        Ok(())
    }
}
pub fn domain() -> ort::Result<OperatorDomain> {
    OperatorDomain::new("")?.add::<ConvInteger>()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_scalar() {
        let k = ConvKernel {
            stride: [1, 1],
            pad: [0; 4],
            dilation: [1, 1],
            group: 1,
        };
        let (s, v) = k
            .compute_inner(
                [1, 1, 2, 3],
                [1, 1, 2, 2],
                &[2, 3, 4, 5, 6, 7],
                &[1, -2, 3, 4],
                2,
                &[-1],
            )
            .unwrap();
        assert_eq!(s, [1, 1, 1, 2]);
        assert_eq!(v, [31, 41]);
    }
    #[test]
    fn per_channel_and_padding() {
        let k = ConvKernel {
            stride: [1, 1],
            pad: [1; 4],
            dilation: [1, 1],
            group: 1,
        };
        let (s, v) = k
            .compute_inner([1, 1, 1, 1], [2, 1, 1, 1], &[4], &[-2, 2], 2, &[-1, 1])
            .unwrap();
        assert_eq!(s, [1, 2, 3, 3]);
        assert_eq!(v[4], -2);
        assert_eq!(v[13], 2);
        assert!(
            v.iter()
                .enumerate()
                .all(|(i, v)| i == 4 || i == 13 || *v == 0)
        );
    }
}
