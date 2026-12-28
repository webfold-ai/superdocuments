// Exact F32 GELU of the admitted source graph. The rational coefficients reproduce the
// corresponding libm 0.2.16 erff regions. Original Sun Microsystems notice preserved:
// Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
// Developed at SunPro, a Sun Microsystems, Inc. business.
// Permission to use, copy, modify, and distribute this software is freely granted,
// provided that this notice is preserved.
fn exact_gelu(a: &V, den: f32) -> Res<V> {
    a.floats()?;
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        return V::new(a.dims.clone(), unsafe { gelu_avx(&a.x, den) });
    }
    unary(a, |x| (x * (libm::erff(x / den) + 1.)) * 0.5)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn gelu_avx(a: &[f32], den: f32) -> Vec<f32> {
    use core::arch::x86_64::*;
    let mut out = vec![0.; a.len()];
    let mut i = 0;
    unsafe {
        let vden = _mm256_set1_ps(den);
        let vone = _mm256_set1_ps(1.);
        let half = _mm256_set1_ps(0.5);
        let abs_mask = _mm256_set1_epi32(0x7fffffff);
        let sign_mask = _mm256_set1_epi32(i32::MIN);
        while i + 8 <= a.len() {
            let x = _mm256_loadu_ps(a.as_ptr().add(i));
            let q = _mm256_div_ps(x, vden);
            let bits = _mm256_castps_si256(q);
            let absbits = _mm256_and_si256(bits, abs_mask);
            let ab = _mm256_castsi256_ps(absbits);
            let small = _mm256_cmp_ps(ab, _mm256_set1_ps(0.84375), _CMP_LT_OQ);
            let mid = _mm256_cmp_ps(ab, _mm256_set1_ps(1.25), _CMP_LT_OQ);
            let extreme = _mm256_cmp_ps(ab, _mm256_set1_ps(6.), _CMP_GE_OQ);
            let smallbits = _mm256_movemask_ps(small);
            let midbits = _mm256_movemask_ps(mid);
            let exbits = _mm256_movemask_ps(extreme);
            let mut y = _mm256_setzero_ps();
            macro_rules! addmul {
                ($v:expr,$a:expr,$b:expr) => {
                    _mm256_add_ps(_mm256_set1_ps($v), _mm256_mul_ps($a, $b))
                };
            }
            if smallbits != 0 {
                let z = _mm256_mul_ps(q, q);
                let r = addmul!(
                    f32::from_bits(0x3e0375d4),
                    z,
                    addmul!(
                        f32::from_bits(0xbea66beb),
                        z,
                        addmul!(
                            f32::from_bits(0xbce9528f),
                            z,
                            addmul!(
                                f32::from_bits(0xbbbd1489),
                                z,
                                _mm256_set1_ps(f32::from_bits(0xb7c756b1))
                            )
                        )
                    )
                );
                let s = addmul!(
                    1.,
                    z,
                    addmul!(
                        f32::from_bits(0x3ecbbbce),
                        z,
                        addmul!(
                            f32::from_bits(0x3d852a63),
                            z,
                            addmul!(
                                f32::from_bits(0x3ba68116),
                                z,
                                addmul!(
                                    f32::from_bits(0x390aee49),
                                    z,
                                    _mm256_set1_ps(f32::from_bits(0xb684e21a))
                                )
                            )
                        )
                    )
                );
                y = _mm256_add_ps(q, _mm256_mul_ps(q, _mm256_div_ps(r, s)));
                let little =
                    _mm256_cmp_ps(ab, _mm256_set1_ps(f32::from_bits(0x31800000)), _CMP_LT_OQ);
                let tiny = _mm256_mul_ps(
                    _mm256_set1_ps(0.125),
                    _mm256_add_ps(
                        _mm256_mul_ps(_mm256_set1_ps(8.), q),
                        _mm256_mul_ps(_mm256_set1_ps(f32::from_bits(0x3f8375d4)), q),
                    ),
                );
                y = _mm256_blendv_ps(y, tiny, little);
            }
            if (midbits & !smallbits) != 0 {
                let z = _mm256_sub_ps(ab, vone);
                let p = addmul!(
                    f32::from_bits(0xbb1acdc6),
                    z,
                    addmul!(
                        f32::from_bits(0x3ed46805),
                        z,
                        addmul!(
                            f32::from_bits(0xbebe9208),
                            z,
                            addmul!(
                                f32::from_bits(0x3ea2fe54),
                                z,
                                addmul!(
                                    f32::from_bits(0xbde31cc2),
                                    z,
                                    addmul!(
                                        f32::from_bits(0x3d1151b3),
                                        z,
                                        _mm256_set1_ps(f32::from_bits(0xbb0df9c0))
                                    )
                                )
                            )
                        )
                    )
                );
                let q = addmul!(
                    1.,
                    z,
                    addmul!(
                        f32::from_bits(0x3dd9f331),
                        z,
                        addmul!(
                            f32::from_bits(0x3f0a5785),
                            z,
                            addmul!(
                                f32::from_bits(0x3d931ae7),
                                z,
                                addmul!(
                                    f32::from_bits(0x3e013307),
                                    z,
                                    addmul!(
                                        f32::from_bits(0x3c5f6e13),
                                        z,
                                        _mm256_set1_ps(f32::from_bits(0x3c445aa3))
                                    )
                                )
                            )
                        )
                    )
                );
                let erfc = _mm256_sub_ps(
                    _mm256_set1_ps(1. - f32::from_bits(0x3f58560b)),
                    _mm256_div_ps(p, q),
                );
                let yy = _mm256_xor_ps(
                    _mm256_sub_ps(vone, erfc),
                    _mm256_castsi256_ps(_mm256_and_si256(bits, sign_mask)),
                );
                y = _mm256_blendv_ps(y, yy, _mm256_andnot_ps(small, mid));
            }
            if exbits != 0 {
                let yy =
                    _mm256_xor_ps(vone, _mm256_castsi256_ps(_mm256_and_si256(bits, sign_mask)));
                y = _mm256_blendv_ps(y, yy, extreme);
            }
            let mask = midbits | exbits;
            let result = _mm256_mul_ps(_mm256_mul_ps(x, _mm256_add_ps(y, vone)), half);
            _mm256_storeu_ps(out.as_mut_ptr().add(i), result);
            if mask != 255 {
                for j in 0..8 {
                    if mask & (1 << j) == 0 {
                        let x = a[i + j];
                        out[i + j] = (x * (libm::erff(x / den) + 1.)) * 0.5
                    }
                }
            }
            i += 8;
        }
    }
    for j in i..a.len() {
        let x = a[j];
        out[j] = (x * (libm::erff(x / den) + 1.)) * 0.5
    }
    out
}
#[cfg(test)]
#[test]
fn gelu_exact_library_bits() {
    let mut a = vec![0., -0., f32::from_bits(1), -f32::from_bits(1)];
    for base in [0x31800000u32, 0x3f580000, 0x3fa00000, 0x40c00000] {
        for j in -20i32..=20 {
            let f = f32::from_bits((base as i64 + j as i64) as u32);
            a.push(f);
            a.push(-f);
        }
    }
    let mut rng = 37u64;
    for _ in 0..120000 {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
        let f = f32::from_bits((rng >> 32) as u32);
        if f.is_finite() {
            a.push(f.clamp(-100., 100.));
        }
    }
    for den in [1., 1.4142135, 2.] {
        let v = V::new(vec![a.len()], a.clone()).unwrap();
        let z = exact_gelu(&v, den).unwrap();
        for (&a, &b) in a.iter().zip(z.x.iter()) {
            let expected = (a * (libm::erff(a / den) + 1.)) * 0.5;
            assert_eq!(expected.to_bits(), b.to_bits(), "x={a} den={den}");
        }
    }
}
