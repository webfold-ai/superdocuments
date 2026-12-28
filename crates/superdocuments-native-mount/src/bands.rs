//! Conservative single-column, separated horizontal band qualification.
//! The probability map comes from the admitted detector, not from raster heuristics.
use superdocuments::pdf::native_ocr::{Budget, PixelBox, StageRefusal};

const PIXEL_THRESHOLD: f32 = 0.2;
const BAND_SCORE: f64 = 0.4;
const ROW_HOLE: usize = 3;

struct Band {
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
    occupied: Vec<bool>,
    score: f64,
    count: usize,
}
impl Band {
    fn new(width: usize, top: usize) -> Self {
        Self {
            left: width,
            right: 0,
            top,
            bottom: top,
            occupied: vec![false; width],
            score: 0.,
            count: 0,
        }
    }
    fn hit(&mut self, x: usize, y: usize, value: f32) {
        self.left = self.left.min(x);
        self.right = self.right.max(x + 1);
        self.bottom = y + 1;
        self.occupied[x] = true;
        self.score += value as f64;
        self.count += 1;
    }
    fn finish(self, dw: usize, dh: usize, w: usize, h: usize) -> Result<PixelBox, StageRefusal> {
        let (l, r, t, b) = (self.left, self.right, self.top, self.bottom);
        if self.count == 0
            || l >= r
            || t >= b
            || self.score / (self.count as f64) < BAND_SCORE
            || r - l < 2 * (b - t)
        {
            return Err(StageRefusal);
        }
        let mut gap = 0usize;
        for seen in &self.occupied[l..r] {
            if *seen {
                gap = 0;
            } else {
                gap += 1;
                if gap > 2 * (b - t) {
                    return Err(StageRefusal);
                }
            }
        }
        // Preserve the original admitted single-band expansion exactly.
        let d =
            (((r - l) * (b - t)) as f64 * 1.4 / (2 * ((r - l) + (b - t))) as f64).ceil() as usize;
        Ok(PixelBox {
            left: (l.saturating_sub(d) * w / dw) as u32,
            top: (t.saturating_sub(d) * h / dh) as u32,
            right: (((r + d).min(dw) * w).div_ceil(dw)) as u32,
            bottom: (((b + d).min(dh) * h).div_ceil(dh)) as u32,
        })
    }
}

/// A row-projected detector-map segmentation with no guessed text or model changes.
/// Separated bands are emitted top-to-bottom. Refuse ambiguous intersecting padding
/// rather than crop pixels into a neighboring line or guess at multi-column ordering.
pub fn boxes(
    map: &[f32],
    dw: usize,
    dh: usize,
    w: usize,
    h: usize,
    max_lines: usize,
    budget: Budget<'_>,
) -> Result<Vec<PixelBox>, StageRefusal> {
    if dw == 0
        || dh == 0
        || dw > 960
        || dh > 960
        || w == 0
        || h == 0
        || w > 16_000_000
        || h > 16_000_000
        || w.checked_mul(h).is_none_or(|v| v > 16_000_000)
        || dw.checked_mul(dh) != Some(map.len())
        || max_lines == 0
        || max_lines > 2048
        || budget.expired()
    {
        return Err(StageRefusal);
    }
    let mut result = Vec::<PixelBox>::new();
    let mut active: Option<Band> = None;
    for (y, row) in map.chunks_exact(dw).enumerate() {
        if budget.expired() {
            return Err(StageRefusal);
        }
        if row
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            return Err(StageRefusal);
        }
        if !row.iter().any(|&v| v > PIXEL_THRESHOLD) {
            continue;
        }
        if active.as_ref().is_some_and(|b| y + 1 - b.bottom > ROW_HOLE) {
            let rect = active.take().ok_or(StageRefusal)?.finish(dw, dh, w, h)?;
            if result.last().is_some_and(|r| r.bottom > rect.top) {
                return Err(StageRefusal);
            }
            result.push(rect);
            // There is another nonempty band; don't silently truncate it.
            if result.len() >= max_lines {
                return Err(StageRefusal);
            }
        }
        let band = active.get_or_insert_with(|| Band::new(dw, y));
        for (x, &v) in row.iter().enumerate() {
            if v > PIXEL_THRESHOLD {
                band.hit(x, y, v);
            }
        }
    }
    let rect = active.ok_or(StageRefusal)?.finish(dw, dh, w, h)?;
    if budget.expired()
        || result.len() >= max_lines
        || result.last().is_some_and(|r| r.bottom > rect.top)
    {
        return Err(StageRefusal);
    }
    result.push(rect);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    fn budget() -> Budget<'static> {
        Budget {
            scope: "synthetic-test",
            deadline: Instant::now() + Duration::from_secs(30),
        }
    }
    fn paint(map: &mut [f32], w: usize, rect: (usize, usize, usize, usize), value: f32) {
        for y in rect.1..rect.3 {
            map[y * w + rect.0..y * w + rect.2].fill(value);
        }
    }
    #[test]
    fn three_separated_bands_sorted_and_scaled() {
        let mut map = vec![0.; 64 * 64];
        paint(&mut map, 64, (2, 4, 48, 8), 0.8);
        paint(&mut map, 64, (4, 23, 53, 27), 0.9);
        paint(&mut map, 64, (1, 46, 58, 50), 0.7);
        let out = boxes(&map, 64, 64, 128, 128, 3, budget()).unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(
            out[0],
            PixelBox {
                left: 0,
                top: 2,
                right: 102,
                bottom: 22
            }
        );
        assert!(out.windows(2).all(|w| w[0].bottom <= w[1].top));
        assert!(boxes(&map, 64, 64, 128, 128, 2, budget()).is_err());
        assert!(boxes(&map, 64, 64, 128, 128, 1, budget()).is_err());
    }
    #[test]
    fn ambiguous_two_columns_rejected() {
        let mut map = vec![0.; 64 * 64];
        paint(&mut map, 64, (1, 8, 16, 12), 0.9);
        paint(&mut map, 64, (35, 8, 63, 12), 0.9);
        assert!(boxes(&map, 64, 64, 64, 64, 8, budget()).is_err());
    }
    #[test]
    fn overlapping_padding_refused() {
        let mut map = vec![0.; 64 * 64];
        paint(&mut map, 64, (2, 8, 56, 14), 0.9);
        paint(&mut map, 64, (2, 17, 56, 23), 0.9);
        assert!(boxes(&map, 64, 64, 64, 64, 8, budget()).is_err());
    }
    #[test]
    fn malformed_and_empty_maps_refused() {
        let mut map = vec![0.; 64 * 64];
        assert!(boxes(&map, 64, 64, 64, 64, 8, budget()).is_err());
        assert!(boxes(&map[..64], 64, 64, 64, 64, 8, budget()).is_err());
        paint(&mut map, 64, (1, 8, 50, 12), 0.3);
        assert!(boxes(&map, 64, 64, 64, 64, 8, budget()).is_err());
        map[0] = f32::NAN;
        assert!(boxes(&map, 64, 64, 64, 64, 8, budget()).is_err());
        map[0] = 1.1;
        assert!(boxes(&map, 64, 64, 64, 64, 8, budget()).is_err());
        assert!(boxes(
            &map,
            64,
            64,
            64,
            64,
            8,
            Budget {
                scope: "test",
                deadline: Instant::now()
            }
        )
        .is_err());
    }
}
