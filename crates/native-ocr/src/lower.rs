// Geometry plan uses exact source pixels; invalid samples are structural zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SpatialKey {
    h: usize,
    w: usize,
    kh: usize,
    kw: usize,
    sy: usize,
    sx: usize,
    pt: usize,
    pl: usize,
    oh: usize,
    ow: usize,
}
struct SpatialPlan {
    key: SpatialKey,
    padded: usize,
    offsets: Vec<u32>,
}
impl SpatialPlan {
    fn new(key: SpatialKey) -> Self {
        let m = key.oh * key.ow;
        let padded = m.div_ceil(6) * 6;
        let mut offsets = vec![u32::MAX; key.kh * key.kw * padded];
        for ky in 0..key.kh {
            for kx in 0..key.kw {
                let dst =
                    &mut offsets[(ky * key.kw + kx) * padded..(ky * key.kw + kx + 1) * padded];
                for y in 0..key.oh {
                    let yy = (y * key.sy + ky).wrapping_sub(key.pt);
                    if yy >= key.h {
                        continue;
                    }
                    for x in 0..key.ow {
                        let xx = (x * key.sx + kx).wrapping_sub(key.pl);
                        if xx < key.w {
                            dst[y * key.ow + x] = (yy * key.w + xx) as u32
                        }
                    }
                }
            }
        }
        Self {
            key,
            padded,
            offsets,
        }
    }
    fn lower(&self, a: &[f32], ic: usize) -> apeiron::crt_complex::gemm_i8::F32PackedA {
        use apeiron::crt_complex::gemm_i8::F32PackedA;
        let key = self.key;
        let m = key.oh * key.ow;
        let spatial = key.h * key.w;
        let kern = key.kh * key.kw;
        let k = ic * kern;
        assert_eq!(a.len(), ic * spatial);
        F32PackedA::from_tiles(m, k, |k0, kc, out| {
            // A 1x1 unpadded identity grid is already channel-major. Six values are contiguous.
            if kern == 1
                && key.sy == 1
                && key.sx == 1
                && key.pt == 0
                && key.pl == 0
                && key.h == key.oh
                && key.w == key.ow
            {
                for (group, dst) in out.chunks_exact_mut(kc * 6).enumerate() {
                    let pos = group * 6;
                    let len = (m - pos).min(6);
                    for h in 0..kc {
                        let from = (k0 + h) * spatial + pos;
                        dst[h * 6..h * 6 + len].copy_from_slice(&a[from..from + len]);
                    }
                }
            } else {
                for (group, dst) in out.chunks_exact_mut(kc * 6).enumerate() {
                    let pos = group * 6;
                    for h in 0..kc {
                        let kk = k0 + h;
                        let ch = kk / kern;
                        let plane = &a[ch * spatial..(ch + 1) * spatial];
                        let from = (kk % kern) * self.padded + pos;
                        let ix = &self.offsets[from..from + 6];
                        let to = &mut dst[h * 6..h * 6 + 6];
                        for j in 0..6 {
                            let off = ix[j] as usize;
                            if off < spatial {
                                to[j] = plane[off]
                            }
                        }
                    }
                }
            }
        })
    }
}
#[cfg(test)]
#[test]
fn spatial_lower_exact_random() {
    let mut seed = 1337u64;
    let mut next = |n| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 32) as usize) % n
    };
    for _ in 0..750 {
        let (ic, h, w, kh, kw, sy, sx, pt, pl, pb, pr) = (
            1 + next(20),
            1 + next(19),
            1 + next(31),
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
            .map(|i| f32::from_bits(i as u32 | 0x3f000000))
            .collect::<Vec<_>>();
        let key = SpatialKey {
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
        };
        let lowered = SpatialPlan::new(key).lower(&a, ic).rows();
        let panel = panel_exact(&a, ic, h, w, kh, kw, sy, sx, pt, pl, pb, pr, oh, ow);
        assert_eq!(lowered, panel);
    }
}
#[cfg(test)]
#[test]
fn both_packed_source_exact() {
    use apeiron::crt_complex::gemm_i8::{F32PackedA, F32PackedB};
    for (m, n, k) in [
        (1, 17, 31),
        (3, 33, 17),
        (4, 131, 259),
        (24, 125, 253),
        (47, 130, 267),
        (103, 129, 521),
        (128, 257, 1024),
        (229, 257, 1017),
    ] {
        let a = (0..m * k)
            .map(|i| ((i * 137 % 251) as f32 - 125.) / 127.)
            .collect::<Vec<_>>();
        let b = (0..n * k)
            .map(|i| ((i * 113 % 239) as f32 - 119.) / 121.)
            .collect::<Vec<_>>();
        let p = F32PackedA::new(&a, m, k);
        assert_eq!(p.rows(), a);
        let plan = F32PackedB::new(&b, n, k);
        let mut expected = vec![0.; m * n];
        let mut actual = expected.clone();
        plan.multiply(&a, &mut expected, m);
        plan.multiply_packed_a(&p, &mut actual);
        assert!(
            actual
                .iter()
                .zip(&expected)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "{m}x{n}x{k}"
        );
    }
}
#[cfg(test)]
#[test]
fn microkernel_kblock_fma_oracle() {
    use apeiron::crt_complex::gemm_i8::{F32PackedA, F32PackedB};
    let (m, n, k) = (24, 131, 521);
    let a = (0..m * k)
        .map(|i| ((i * 137 % 251) as f32 - 125.) / 127.)
        .collect::<Vec<_>>();
    let b = (0..n * k)
        .map(|i| ((i * 113 % 239) as f32 - 119.) / 121.)
        .collect::<Vec<_>>();
    let p = F32PackedA::new(&a, m, k);
    let plan = F32PackedB::new(&b, n, k);
    let mut actual = vec![0.; m * n];
    plan.multiply_packed_a(&p, &mut actual);
    for i in 0..m {
        for j in 0..n {
            let mut total = 0f32;
            for k0 in (0..k).step_by(256) {
                let mut sum = 0f32;
                for h in k0..(k0 + 256).min(k) {
                    sum = a[i * k + h].mul_add(b[j * k + h], sum)
                }
                total = if k0 == 0 { sum } else { total + sum };
            }
            assert_eq!(actual[i * n + j].to_bits(), total.to_bits(), "{i},{j}");
        }
    }
}
