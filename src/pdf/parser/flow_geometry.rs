//! Page-local exact right-margin preparation for positioned PDF lines.
//!
//! The previous line geometry compared every pair of line starts. The same
//! closed window now reads a sorted x-start index with a range-maximum tree.
//! Once prepared, each stable source-line ordinal owns its right margin.
//! Preparation is O(n log n), storage O(n); reading a prepared result is O(1).
//! No global cache, quantization, text/heading changes, or source reordering.

#[derive(Clone, Copy, Debug)]
pub(super) struct LineExtent {
    pub x0: f64,
    pub x1: f64,
    pub size: f64,
}

// Preserve the old geometry even on uncommon malformed coordinates; the
// existing large-page approximation is also deliberately unchanged.
fn exact_scan(extents: &[LineExtent], i: usize) -> f64 {
    let q = extents[i];
    let tol = 2.0 * q.size.max(1.0);
    extents.iter().fold(q.x1, |right, other| {
        if (other.x0 - q.x0).abs() <= tol {
            right.max(other.x1)
        } else {
            right
        }
    })
}

pub(super) fn column_rights(extents: &[LineExtent]) -> Vec<f64> {
    let n = extents.len();
    if n > 2500 {
        let page_right = extents.iter().map(|x| x.x1).fold(f64::MIN, f64::max);
        return vec![page_right; n];
    }
    // Tiny pages avoid an extra allocation. Signed zero, NaN and infinity
    // retain the previous scan's exact order and f64::max behavior.
    let strange = |v: f64| !v.is_finite() || v.to_bits() == (-0.0f64).to_bits();
    if n < 32
        || extents.iter().any(|e| {
            strange(e.x0)
                || strange(e.x1)
                || strange(e.size)
                || !(2.0 * e.size.max(1.0)).is_finite()
        })
    {
        return (0..n).map(|i| exact_scan(extents, i)).collect();
    }
    // Same left margin: all intervals contain every line start. This common
    // fully aligned page requires just a single fold and ordinal lookup.
    if extents.iter().all(|e| e.x0 == extents[0].x0) {
        let right = extents.iter().map(|e| e.x1).fold(f64::MIN, f64::max);
        return vec![right; n];
    }

    let mut sorted: Vec<_> = (0..n).collect();
    sorted.sort_unstable_by(|&a, &b| extents[a].x0.total_cmp(&extents[b].x0).then(a.cmp(&b)));
    let base = n.next_power_of_two();
    let mut tree = vec![f64::MIN; 2 * base];
    for (leaf, &i) in sorted.iter().enumerate() {
        tree[base + leaf] = extents[i].x1;
    }
    for node in (1..base).rev() {
        tree[node] = tree[2 * node].max(tree[2 * node + 1]);
    }

    extents
        .iter()
        .map(|q| {
            let tol = 2.0 * q.size.max(1.0);
            // Compare the SAME signed subtraction as the original absolute
            // distance predicate. Avoid center +/- tolerance rounding drift.
            let lo = sorted.partition_point(|&j| extents[j].x0 - q.x0 < -tol);
            let hi = sorted.partition_point(|&j| extents[j].x0 - q.x0 <= tol);
            let (mut left, mut right) = (base + lo, base + hi);
            let mut max = q.x1;
            while left < right {
                if left & 1 != 0 {
                    max = max.max(tree[left]);
                    left += 1;
                }
                if right & 1 != 0 {
                    right -= 1;
                    max = max.max(tree[right]);
                }
                left /= 2;
                right /= 2;
            }
            max
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn oracle(e: &[LineExtent]) -> Vec<f64> {
        if e.len() > 2500 {
            vec![e.iter().map(|q| q.x1).fold(f64::MIN, f64::max); e.len()]
        } else {
            e.iter()
                .map(|a| {
                    let mut max = a.x1;
                    for b in e {
                        if (b.x0 - a.x0).abs() <= 2.0 * a.size.max(1.0) {
                            max = max.max(b.x1);
                        }
                    }
                    max
                })
                .collect()
        }
    }
    fn check(e: &[LineExtent]) {
        let a = column_rights(e);
        let b = oracle(e);
        assert_eq!(a.len(), b.len());
        for (i, (a, b)) in a.into_iter().zip(b).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "source ordinal {i}");
        }
    }
    fn build(n: usize, seed: u64) -> Vec<LineExtent> {
        let mut s = seed;
        let mut next = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            s >> 32
        };
        (0..n)
            .map(|i| {
                let x = match seed % 5 {
                    0 => 42.,
                    1 => ((i % 3) * 100) as f64,
                    2 => (next() % 1000) as f64 / 7.,
                    3 => (next() % 100) as f64 - 50.,
                    _ => i as f64 * 2.,
                };
                let width = (next() % 150) as f64 / 3.;
                let size = (next() % 45) as f64 / 3. - 2.;
                LineExtent {
                    x0: x,
                    x1: x + width,
                    size,
                }
            })
            .collect()
    }
    #[test]
    fn generated_mixed_and_same_origin_layouts() {
        for seed in 0..256 {
            let n = (seed * 29 % 287) as usize;
            check(&build(n, seed));
        }
    }
    #[test]
    fn bounded_page_cutoff_and_empty() {
        for n in [0, 1, 31, 32, 2499, 2500, 2501, 2600] {
            check(&build(n, 3));
        }
    }
    #[test]
    fn closed_window_exact_ulp_and_large_finite_coordinates() {
        let mut a = build(40, 4);
        a[0] = LineExtent {
            x0: 10.,
            x1: 100.,
            size: 2.5,
        };
        a[1] = LineExtent {
            x0: 15.,
            x1: 200.,
            size: 1.,
        };
        a[2] = LineExtent {
            x0: f64::from_bits(15f64.to_bits() + 1),
            x1: 300.,
            size: 1.,
        };
        a[3] = LineExtent {
            x0: f64::from_bits(5f64.to_bits() - 1),
            x1: 400.,
            size: 1.,
        };
        a[4] = LineExtent {
            x0: -f64::MAX,
            x1: f64::MAX,
            size: 1.,
        };
        a[5] = LineExtent {
            x0: f64::MAX,
            x1: 0.,
            size: 1.,
        };
        check(&a);
    }
    #[test]
    fn anomalous_coordinates_preserve_reference() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0, f64::MAX] {
            for field in 0..3 {
                let mut a = build(40, 3);
                match field {
                    0 => a[10].x0 = bad,
                    1 => a[10].x1 = bad,
                    _ => a[10].size = bad,
                }
                check(&a);
            }
        }
    }
    #[test]
    fn ordinals_and_duplicate_starts() {
        let mut a = build(120, 1);
        check(&a);
        a.rotate_left(63);
        check(&a);
        a.reverse();
        check(&a);
        a[99].x1 = -1.0;
        check(&a);
    }
}
