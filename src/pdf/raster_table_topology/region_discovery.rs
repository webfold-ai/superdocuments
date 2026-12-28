//! Discover independent closed-rule hypotheses from page-local source runs.
//! Connect only actual perpendicular ink; no learned thresholds, table text or
//! inferred missing boundaries. Existing inspect() remains the admission gate.
use super::super::{
    native_ocr::{Budget, PixelBox, Raster},
    parser::RuleSets,
};
use super::{
    inspect_bound, raster_digest, AxisBand, Refusal, Source, TableEvidence, MAX_BAND, MAX_PIXELS,
    MIN_RUN,
};
use std::collections::BTreeSet;

const MAX_SCAN_RUNS: usize = 32_768;
const MAX_BAND_RUNS: usize = 8_192;
const MAX_PAIR_CHECKS: usize = 262_144;
const MAX_REGIONS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionCandidate {
    region: PixelBox,
    geometry: Result<TableEvidence, Refusal>,
}
impl RegionCandidate {
    pub fn region(&self) -> PixelBox {
        self.region
    }
    pub fn geometry(&self) -> Result<&TableEvidence, Refusal> {
        self.geometry.as_ref().map_err(|e| *e)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RasterTableDiscovery {
    raster_sha256: String,
    raster_width: u32,
    raster_height: u32,
    raster_channels: u8,
    scoped_region: PixelBox,
    components: usize,
    candidates: Vec<RegionCandidate>,
}
impl RasterTableDiscovery {
    pub fn raster_sha256(&self) -> &str {
        &self.raster_sha256
    }
    pub fn scoped_region(&self) -> PixelBox {
        self.scoped_region
    }
    pub fn components(&self) -> usize {
        self.components
    }
    pub fn candidates(&self) -> &[RegionCandidate] {
        &self.candidates
    }
    /// This is geometry evidence only. A completed scan is not proof that all
    /// document tables are found, nor that any cell has recognized content.
    pub fn receipt_term(&self) -> wirefold::codec::syntax::SyntaxTerm {
        use wirefold::codec::syntax::{Atom, SyntaxTerm as T};
        fn txt(s: &str) -> T {
            T::B(Atom::Str(s.into()))
        }
        fn n(v: impl ToString) -> T {
            T::B(Atom::Num(v.to_string()))
        }
        fn rect(b: PixelBox) -> T {
            T::Fourth(vec![n(b.left), n(b.top), n(b.right), n(b.bottom)])
        }
        T::Bu(vec![
            (
                "schema".into(),
                txt("superdocuments.raster_table_discovery.v1"),
            ),
            ("raster_sha256".into(), txt(&self.raster_sha256)),
            ("raster_width".into(), n(self.raster_width)),
            ("raster_height".into(), n(self.raster_height)),
            ("raster_channels".into(), n(self.raster_channels)),
            ("scoped_region".into(), rect(self.scoped_region)),
            ("rule_components".into(), n(self.components)),
            (
                "candidates".into(),
                T::Fourth(
                    self.candidates
                        .iter()
                        .map(|c| {
                            let (geometry, reason) = match &c.geometry {
                                Ok(e) => (e.receipt_term(), T::Unknown),
                                Err(e) => (T::Unknown, txt(&format!("{e:?}"))),
                            };
                            T::Bu(vec![
                                ("region".into(), rect(c.region)),
                                ("geometry".into(), geometry),
                                ("reason".into(), reason),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("source_pdf_binding".into(), T::Unknown),
            ("table_recall_complete".into(), T::Unknown),
            ("table_content_complete".into(), T::Unknown),
        ])
    }
}

#[derive(Clone, Copy)]
struct ScanRun {
    axis: u32,
    lo: u32,
    hi: u32,
}
#[derive(Clone, Copy)]
struct BandRun {
    band: AxisBand,
    lo: u32,
    hi: u32,
}

/// Maximal source runs per scanline. Adjacent scanlines join only if their
/// observed overlap is at least the existing minimum supported run length.
fn band_runs(
    src: &Source<'_>,
    horizontal: bool,
    budget: Budget<'_>,
) -> Result<Vec<BandRun>, Refusal> {
    let (first, last, lo, hi) = src.ranges(horizontal);
    let mut runs = Vec::<ScanRun>::new();
    for axis in first..last {
        if budget.expired() {
            return Err(Refusal::Deadline);
        }
        let mut start = None;
        for p in lo..=hi {
            let dark = p != hi
                && if horizontal {
                    src.dark(p, axis)
                } else {
                    src.dark(axis, p)
                };
            if dark {
                start.get_or_insert(p);
            } else if let Some(s) = start.take() {
                if p - s >= MIN_RUN {
                    if runs.len() == MAX_SCAN_RUNS {
                        return Err(Refusal::ComponentLimit);
                    }
                    runs.push(ScanRun {
                        axis: axis as u32,
                        lo: s as u32,
                        hi: p as u32,
                    });
                }
            }
        }
    }
    let mut sets = RuleSets::new(runs.len());
    let mut begin = 0;
    let mut prev = (0, 0);
    while begin < runs.len() {
        if budget.expired() {
            return Err(Refusal::Deadline);
        }
        let axis = runs[begin].axis;
        let end = begin + runs[begin..].partition_point(|r| r.axis == axis);
        if prev.0 < prev.1 && runs[prev.0].axis.checked_add(1) == Some(axis) {
            let (mut i, mut j) = (prev.0, begin);
            while i < prev.1 && j < end {
                let a = runs[i];
                let b = runs[j];
                let overlap = a.hi.min(b.hi).saturating_sub(a.lo.max(b.lo));
                if overlap >= MIN_RUN as u32 {
                    sets.join(i, j);
                }
                if a.hi <= b.hi {
                    i += 1;
                }
                if b.hi <= a.hi {
                    j += 1;
                }
            }
        }
        prev = (begin, end);
        begin = end;
    }
    let mut aggregated = vec![None::<BandRun>; runs.len()];
    for (i, r) in runs.into_iter().enumerate() {
        if budget.expired() {
            return Err(Refusal::Deadline);
        }
        let root = sets.find(i);
        match &mut aggregated[root] {
            Some(a) => {
                a.band.start = a.band.start.min(r.axis);
                a.band.end = a.band.end.max(r.axis + 1);
                a.lo = a.lo.min(r.lo);
                a.hi = a.hi.max(r.hi);
            }
            None => {
                aggregated[root] = Some(BandRun {
                    band: AxisBand {
                        start: r.axis,
                        end: r.axis + 1,
                    },
                    lo: r.lo,
                    hi: r.hi,
                })
            }
        }
    }
    let mut result: Vec<_> = aggregated
        .into_iter()
        .flatten()
        .filter(|r| r.band.end - r.band.start <= MAX_BAND as u32)
        .collect();
    if result.len() > MAX_BAND_RUNS {
        return Err(Refusal::ComponentLimit);
    }
    result.sort_unstable_by_key(|r| (r.band.start, r.band.end, r.lo, r.hi));
    Ok(result)
}

fn bounds(r: BandRun, horizontal: bool) -> PixelBox {
    if horizontal {
        PixelBox {
            left: r.lo,
            right: r.hi,
            top: r.band.start,
            bottom: r.band.end,
        }
    } else {
        PixelBox {
            left: r.band.start,
            right: r.band.end,
            top: r.lo,
            bottom: r.hi,
        }
    }
}
fn union(a: PixelBox, b: PixelBox) -> PixelBox {
    PixelBox {
        left: a.left.min(b.left),
        right: a.right.max(b.right),
        top: a.top.min(b.top),
        bottom: a.bottom.max(b.bottom),
    }
}
fn overlaps(a: PixelBox, b: PixelBox) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}
fn crossing(src: &Source<'_>, h: BandRun, v: BandRun) -> bool {
    // Both runs cover the other's observed axis center, and the common
    // source-pixel rectangle contains real ink. Merely adjacent boxes don't join.
    let hc = h.band.center() as u32;
    let vc = v.band.center() as u32;
    if vc < h.lo || vc >= h.hi || hc < v.lo || hc >= v.hi {
        return false;
    }
    let a = bounds(h, true);
    let b = bounds(v, false);
    let l = a.left.max(b.left) as usize;
    let r = a.right.min(b.right) as usize;
    let t = a.top.max(b.top) as usize;
    let d = a.bottom.min(b.bottom) as usize;
    (t..d).any(|y| (l..r).any(|x| src.dark(x, y)))
}
#[derive(Default)]
struct RegionAcc {
    bounds: Option<PixelBox>,
    horizontal: BTreeSet<usize>,
    vertical: BTreeSet<usize>,
}

/// Source-connected rule components, not page-wide axes. Independent tables
/// may share rows or columns without becoming one region.
pub fn discover(
    raster: Raster<'_>,
    region: PixelBox,
    budget: Budget<'_>,
) -> Result<RasterTableDiscovery, Refusal> {
    if budget.expired() {
        return Err(Refusal::Deadline);
    }
    let (w, h, c) = (
        raster.width as usize,
        raster.height as usize,
        raster.channels as usize,
    );
    let pixels = w.checked_mul(h).ok_or(Refusal::Bounds)?;
    if !matches!(c, 1 | 3)
        || pixels > MAX_PIXELS
        || pixels.checked_mul(c) != Some(raster.pixels.len())
        || region.left >= region.right
        || region.top >= region.bottom
        || region.right > raster.width
        || region.bottom > raster.height
        || region.right - region.left < 64
        || region.bottom - region.top < 64
    {
        return Err(Refusal::Bounds);
    }
    let src = Source {
        pixels: raster.pixels,
        width: w,
        channels: c,
        region,
    };
    let hs = band_runs(&src, true, budget)?;
    let vs = band_runs(&src, false, budget)?;
    let n = hs
        .len()
        .checked_add(vs.len())
        .filter(|&n| n <= MAX_BAND_RUNS)
        .ok_or(Refusal::ComponentLimit)?;
    let mut sets = RuleSets::new(n);
    let mut pair_checks = 0;
    for (i, &hrun) in hs.iter().enumerate() {
        if budget.expired() {
            return Err(Refusal::Deadline);
        }
        let lo = vs.partition_point(|v| v.band.start < hrun.lo.saturating_sub(MAX_BAND as u32));
        let hi = vs.partition_point(|v| v.band.start < hrun.hi);
        for (j, &vrun) in vs[lo..hi].iter().enumerate() {
            pair_checks += 1;
            if pair_checks > MAX_PAIR_CHECKS {
                return Err(Refusal::ComponentLimit);
            }
            if budget.expired() {
                return Err(Refusal::Deadline);
            }
            if crossing(&src, hrun, vrun) {
                sets.join(i, hs.len() + lo + j);
            }
        }
    }
    let mut groups: Vec<RegionAcc> = (0..n).map(|_| RegionAcc::default()).collect();
    for (i, run) in hs.iter().copied().chain(vs.iter().copied()).enumerate() {
        if budget.expired() {
            return Err(Refusal::Deadline);
        }
        let horizontal = i < hs.len();
        let g = &mut groups[sets.find(i)];
        let b = bounds(run, horizontal);
        g.bounds = Some(g.bounds.map_or(b, |a| union(a, b)));
        if horizontal {
            g.horizontal.insert(run.band.center());
        } else {
            g.vertical.insert(run.band.center());
        }
    }
    let components = groups.iter().filter(|g| g.bounds.is_some()).count();
    let mut regions: Vec<_> = groups
        .into_iter()
        .filter_map(|g| {
            if g.horizontal.len() >= 3 && g.vertical.len() >= 3 {
                g.bounds
            } else {
                None
            }
        })
        .collect();
    if regions.len() > MAX_REGIONS {
        return Err(Refusal::ComponentLimit);
    }
    regions.sort_unstable_by_key(|b| (b.top, b.left, b.bottom, b.right));
    for i in 0..regions.len() {
        if regions[i + 1..].iter().any(|&b| overlaps(regions[i], b)) {
            return Err(Refusal::OverlappingComponents);
        }
    }
    if budget.expired() {
        return Err(Refusal::Deadline);
    }
    let digest = raster_digest(raster.pixels);
    if budget.expired() {
        return Err(Refusal::Deadline);
    }
    let mut candidates = Vec::with_capacity(regions.len());
    for region in regions {
        if budget.expired() {
            return Err(Refusal::Deadline);
        }
        let geometry = inspect_bound(
            Raster {
                width: raster.width,
                height: raster.height,
                channels: raster.channels,
                pixels: raster.pixels,
            },
            region,
            budget,
            Some(&digest),
        );
        if matches!(geometry, Err(Refusal::Deadline)) {
            return Err(Refusal::Deadline);
        }
        candidates.push(RegionCandidate { region, geometry });
    }
    if budget.expired() {
        return Err(Refusal::Deadline);
    }
    Ok(RasterTableDiscovery {
        raster_sha256: digest,
        raster_width: raster.width,
        raster_height: raster.height,
        raster_channels: raster.channels,
        scoped_region: region,
        components,
        candidates,
    })
}

#[cfg(test)]
mod tests {
    use super::super::Disposition;
    use super::*;
    use std::time::{Duration, Instant};
    const W: usize = 340;
    const H: usize = 340;
    fn box_(left: u32, top: u32, right: u32, bottom: u32) -> PixelBox {
        PixelBox {
            left,
            top,
            right,
            bottom,
        }
    }
    fn budget() -> Budget<'static> {
        Budget {
            scope: "fixture",
            deadline: Instant::now() + Duration::from_secs(30),
        }
    }
    fn grid(p: &mut [u8], x: usize, y: usize, open: bool) {
        for dy in 0..=128 {
            for dx in 0..=128 {
                if (!open && dy == 0) || [64, 128].contains(&dy) || [0, 64, 128].contains(&dx) {
                    p[(y + dy) * W + x + dx] = 0;
                }
            }
        }
    }
    fn run(p: &[u8]) -> RasterTableDiscovery {
        discover(
            Raster {
                width: W as u32,
                height: H as u32,
                channels: 1,
                pixels: p,
            },
            box_(0, 0, W as u32, H as u32),
            budget(),
        )
        .unwrap()
    }
    #[test]
    fn same_source_rows_and_columns_do_not_join_independent_tables() {
        let mut p = vec![255; W * H];
        grid(&mut p, 16, 24, false);
        grid(&mut p, 176, 24, false);
        grid(&mut p, 16, 184, false);
        // A broad unrelated heading and short mixed-page body strokes.
        for y in 2..12 {
            for x in 10..160 {
                p[y * W + x] = 0;
            }
        }
        for y in 170..178 {
            for x in 10..85 {
                if x % 4 != 0 {
                    p[y * W + x] = 0;
                }
            }
        }
        let r = run(&p);
        assert_eq!(
            r.candidates()
                .iter()
                .map(RegionCandidate::region)
                .collect::<Vec<_>>(),
            [
                box_(16, 24, 145, 153),
                box_(176, 24, 305, 153),
                box_(16, 184, 145, 313)
            ]
        );
        for c in r.candidates() {
            let e = c.geometry().unwrap();
            assert_eq!(e.disposition(), Disposition::EnclosedCandidate);
            assert_eq!(e.spans().len(), 4);
            assert_eq!(e.raster_sha256(), r.raster_sha256());
        }
        use wirefold::codec::syntax::{cerealize_term, decerealize_term, SyntaxTerm as T};
        let term = r.receipt_term();
        assert_eq!(decerealize_term(&cerealize_term(&term)).unwrap(), term);
        let T::Bu(fields) = term else { panic!() };
        assert_eq!(
            fields
                .iter()
                .find(|f| f.0 == "table_recall_complete")
                .unwrap()
                .1,
            T::Unknown
        );
    }
    #[test]
    fn bridge_between_tables_is_not_two_independent_complete_lattices() {
        let mut p = vec![255; W * H];
        grid(&mut p, 16, 24, false);
        grid(&mut p, 176, 24, false);
        for x in 144..=176 {
            p[88 * W + x] = 0;
        }
        let r = run(&p);
        assert_eq!(r.candidates().len(), 1);
        assert!(r.candidates()[0]
            .geometry()
            .map_or(true, |e| e.disposition() != Disposition::EnclosedCandidate));
    }
    #[test]
    fn open_frame_and_nonrule_strokes_do_not_invent_cells() {
        let mut p = vec![255; W * H];
        grid(&mut p, 16, 24, true);
        let r = run(&p);
        assert!(r
            .candidates()
            .iter()
            .all(|c| c.geometry().map_or(true, |e| e.spans().is_empty())));
        let mut p = vec![255; W * H];
        for y in [16, 40, 64, 88] {
            for x in 12..190 {
                p[y * W + x] = 0;
            }
        }
        assert!(run(&p).candidates().is_empty());
    }
    #[test]
    fn deadline_and_extent_refuse_without_partial_result() {
        assert_eq!(
            discover(
                Raster {
                    width: 100,
                    height: 100,
                    channels: 1,
                    pixels: &[0; 10]
                },
                box_(0, 0, 100, 100),
                budget()
            )
            .unwrap_err(),
            Refusal::Bounds
        );
        let p = vec![255; W * H];
        assert_eq!(
            discover(
                Raster {
                    width: W as u32,
                    height: H as u32,
                    channels: 1,
                    pixels: &p
                },
                box_(0, 0, W as u32, H as u32),
                Budget {
                    scope: "x",
                    deadline: Instant::now()
                }
            )
            .unwrap_err(),
            Refusal::Deadline
        );
    }
}
