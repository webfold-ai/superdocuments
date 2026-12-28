//! Experimental optical reconstruction for explicitly selected low-resolution
//! grayscale line crops. This is NOT a default OCR policy. The fixed 2x
//! Catmull-Rom reconstruction clamps each output to its local 2x2 source
//! extrema, then performs a bounded, mild 0.5 unsharp pass. No dictionary,
//! script conversion, confidence claim or text correction is performed.
//! A fixed candidate improved one independent low-DPI print evaluation but
//! worsened another. Callers must explicitly opt in after domain validation;
//! this module does not choose a model, infer DPI, or change legacy defaults.
//!
//! The exact fixed phases are integer fractions of 128; separability avoids
//! repeated 16-tap interpolation and is bit-identical to the direct f64
//! reference. The recognizer's normalization still runs once afterward.

const MAX_HEIGHT: usize = 24;
const MAX_REC_WIDTH: usize = 3200;
const PHASE: [[i32; 4]; 2] = [[-3, 29, 111, -9], [-9, 111, 29, -3]];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpticalError {
    Bounds,
    Stride,
    Allocation,
}

/// Row-major grayscale samples. The input must be an explicitly authorized,
/// already isolated low-resolution line; larger images are refused.
pub fn reconstruct_gray_line_2x<'a>(
    rows: impl Iterator<Item = &'a [u8]>,
    w: usize,
    h: usize,
) -> Result<Vec<u8>, OpticalError> {
    if w == 0
        || h == 0
        || h > MAX_HEIGHT
        || w > 8192
        || w.checked_mul(48)
            .and_then(|v| v.checked_add(h - 1))
            .map_or(true, |v| v / h > MAX_REC_WIDTH)
    {
        return Err(OpticalError::Bounds);
    }
    let p: Vec<_> = rows.take(h + 1).collect();
    if p.len() != h || p.iter().any(|row| row.len() != w) {
        return Err(OpticalError::Stride);
    }
    let ow = w * 2;
    let oh = h * 2;
    let n = ow.checked_mul(oh).ok_or(OpticalError::Bounds)?;
    let mut horizontal = Vec::new();
    horizontal
        .try_reserve_exact(ow * h)
        .map_err(|_| OpticalError::Allocation)?;
    let clamp = |i: isize, len: usize| i.clamp(0, len as isize - 1) as usize;
    for row in &p {
        for x in 0..ow {
            let i = (x / 2) as isize - isize::from(x % 2 == 0);
            let sum = PHASE[x % 2]
                .iter()
                .enumerate()
                .map(|(k, c)| c * i32::from(row[clamp(i + k as isize - 1, w)]))
                .sum::<i32>();
            horizontal.push(sum);
        }
    }
    let mut reconstructed = Vec::new();
    reconstructed
        .try_reserve_exact(n)
        .map_err(|_| OpticalError::Allocation)?;
    for y in 0..oh {
        let j = (y / 2) as isize - isize::from(y % 2 == 0);
        let (a, b) = (clamp(j, h), clamp(j + 1, h));
        for x in 0..ow {
            let i = (x / 2) as isize - isize::from(x % 2 == 0);
            let (c, d) = (clamp(i, w), clamp(i + 1, w));
            let local = [p[a][c], p[a][d], p[b][c], p[b][d]];
            let lo = i32::from(*local.iter().min().unwrap()) * 16384;
            let hi = i32::from(*local.iter().max().unwrap()) * 16384;
            let v = PHASE[y % 2]
                .iter()
                .enumerate()
                .map(|(k, c)| c * horizontal[clamp(j + k as isize - 1, h) * ow + x])
                .sum::<i32>();
            reconstructed.push(((v.clamp(lo, hi) + 8192) / 16384) as u8);
        }
    }
    let mut sharpened = Vec::new();
    sharpened
        .try_reserve_exact(n)
        .map_err(|_| OpticalError::Allocation)?;
    sharpened.extend_from_slice(&reconstructed);
    for y in 1..oh - 1 {
        for x in 1..ow - 1 {
            let k = y * ow + x;
            let v = 12 * i32::from(reconstructed[k])
                - [
                    reconstructed[k - 1],
                    reconstructed[k + 1],
                    reconstructed[k - ow],
                    reconstructed[k + ow],
                ]
                .into_iter()
                .map(i32::from)
                .sum::<i32>();
            sharpened[k] = ((v.max(0) + 4) / 8).min(255) as u8;
        }
    }
    Ok(sharpened)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn direct(w: usize, h: usize, b: &[u8]) -> Vec<u8> {
        let k = |t: f64| {
            let x = t.abs();
            if x <= 1. {
                1.5 * x * x * x - 2.5 * x * x + 1.
            } else if x < 2. {
                -0.5 * x * x * x + 2.5 * x * x - 4. * x + 2.
            } else {
                0.
            }
        };
        let (ow, oh) = (2 * w, 2 * h);
        let mut out = vec![0; ow * oh];
        for y in 0..oh {
            let sy = (y as f64 + 0.5) / 2. - 0.5;
            let iy = sy.floor() as isize;
            for x in 0..ow {
                let sx = (x as f64 + 0.5) / 2. - 0.5;
                let ix = sx.floor() as isize;
                let (mut z, mut lo, mut hi) = (0., 255., 0.);
                for j in -1..=2 {
                    let yy = (iy + j).clamp(0, h as isize - 1) as usize;
                    for i in -1..=2 {
                        let xx = (ix + i).clamp(0, w as isize - 1) as usize;
                        let p = b[yy * w + xx] as f64;
                        z += k(sy - (iy + j) as f64) * k(sx - (ix + i) as f64) * p;
                        if (0..=1).contains(&j) && (0..=1).contains(&i) {
                            if p < lo {
                                lo = p
                            }
                            if p > hi {
                                hi = p
                            }
                        }
                    }
                }
                out[y * ow + x] = z.clamp(lo, hi).round() as u8;
            }
        }
        let old = out.clone();
        for y in 1..oh - 1 {
            for x in 1..ow - 1 {
                let i = y * ow + x;
                let p = old[i] as f64;
                let a = (old[i - 1] as f64
                    + old[i + 1] as f64
                    + old[i - ow] as f64
                    + old[i + ow] as f64)
                    / 4.;
                out[i] = (p + 0.5 * (p - a)).round().clamp(0., 255.) as u8;
            }
        }
        out
    }
    #[test]
    fn exact_fixed_phases() {
        let mut state = 0x4567abcd_u32;
        for h in 1..=24 {
            for w in [1, 2, 3, 7, 31, 64] {
                if 48 * w > MAX_REC_WIDTH * h {
                    continue;
                }
                for _ in 0..7 {
                    let p = (0..w * h)
                        .map(|_| {
                            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                            (state >> 24) as u8
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(
                        reconstruct_gray_line_2x(p.chunks_exact(w), w, h).unwrap(),
                        direct(w, h, &p)
                    );
                }
            }
        }
    }
    #[test]
    fn constant_and_boundaries() {
        for v in [0, 1, 127, 254, 255] {
            let p = [v; 12];
            assert_eq!(
                reconstruct_gray_line_2x(p.chunks_exact(4), 4, 3).unwrap(),
                vec![v; 48]
            );
        }
        assert!(reconstruct_gray_line_2x(std::iter::empty(), usize::MAX, usize::MAX).is_err());
        assert!(reconstruct_gray_line_2x(std::iter::empty(), 1, 25).is_err());
        let p = [1, 2];
        assert_eq!(
            reconstruct_gray_line_2x(std::iter::once(&p[..]), 2, 2),
            Err(OpticalError::Stride)
        );
        assert_eq!(
            reconstruct_gray_line_2x(p.chunks_exact(1), 1, 1),
            Err(OpticalError::Stride)
        );
        assert_eq!(
            reconstruct_gray_line_2x(std::iter::once(&p[..]), 1, 1),
            Err(OpticalError::Stride)
        );
    }
}
