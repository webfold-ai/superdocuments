//! Opt-in geometric evidence for a bounded axis-aligned raster table region.
//! A visible enclosure and clear corridor are only a *candidate* partition:
//! white ink absence cannot prove an intentional merge. No OCR or table-text
//! projection happens here, and ambiguous/open partitions carry no cells.
use super::native_ocr::{Budget, PixelBox, Raster};

const MAX_PIXELS: usize = 6_000_000;
const MAX_CELLS: usize = 600;
const MAX_AXES: usize = 64;
const MIN_RUN: usize = 8;
const MAX_BAND: usize = 8;
const DARK: u32 = 230; // existing archived raster-grid intensity convention

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisBand {
    pub start: u32,
    /// Exclusive source pixel coordinate.
    pub end: u32,
}
impl AxisBand {
    fn center(self) -> usize {
        (self.start as usize + self.end as usize - 1) / 2
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeEvidence {
    ContinuousInk,
    /// No dark sample in the tested interior strip, not proven semantic merge.
    ClearCorridor,
    Ambiguous,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    /// Geometric candidate only; caller must qualify source meaning and cell content.
    EnclosedCandidate,
    OpenOrDangling,
    AmbiguousEdge,
    NonRectangular,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellSpan {
    pub row_start: usize,
    pub row_end: usize,
    pub col_start: usize,
    pub col_end: usize,
    /// Source pixel rectangle (top-left origin), not PDF points or inferred ink bbox.
    pub rect: PixelBox,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableEvidence {
    region: PixelBox,
    raster_width: u32,
    raster_height: u32,
    raster_channels: u8,
    raster_sha256: String,
    row_bands: Vec<AxisBand>,
    col_bands: Vec<AxisBand>,
    /// (rows + 1) × cols, row-major.
    horizontal: Vec<EdgeEvidence>,
    /// rows × (cols + 1), row-major.
    vertical: Vec<EdgeEvidence>,
    disposition: Disposition,
    /// Empty for every unresolved disposition. Not recognized cells.
    spans: Vec<CellSpan>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Bounds,
    AxisLimit,
    InsufficientAxes,
    Deadline,
    ComponentLimit,
    OverlappingComponents,
}
struct Source<'a> {
    pixels: &'a [u8],
    width: usize,
    channels: usize,
    region: PixelBox,
}
impl Source<'_> {
    fn dark(&self, x: usize, y: usize) -> bool {
        let i = (y * self.width + x) * self.channels;
        if self.channels == 1 {
            u32::from(self.pixels[i]) < DARK
        } else {
            let p = &self.pixels[i..i + 3];
            (299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2]) + 500) / 1000
                < DARK
        }
    }
    fn along(&self, horizontal: bool, band: AxisBand, pos: usize) -> bool {
        (band.start as usize..band.end as usize).any(|a| {
            if horizontal {
                self.dark(pos, a)
            } else {
                self.dark(a, pos)
            }
        })
    }
    fn ranges(&self, horizontal: bool) -> (usize, usize, usize, usize) {
        let r = self.region;
        if horizontal {
            (
                r.top as usize,
                r.bottom as usize,
                r.left as usize,
                r.right as usize,
            )
        } else {
            (
                r.left as usize,
                r.right as usize,
                r.top as usize,
                r.bottom as usize,
            )
        }
    }
    fn axes(&self, horizontal: bool, budget: Budget<'_>) -> Result<Vec<AxisBand>, Refusal> {
        let (first, last, lo, hi) = self.ranges(horizontal);
        let mut bands = Vec::<AxisBand>::new();
        let mut start = None;
        for a in first..=last {
            if budget.expired() {
                return Err(Refusal::Deadline);
            }
            // Last is a sentinel, never read as a pixel.
            let qualifies = if a == last {
                false
            } else {
                let mut n = 0;
                (lo..hi).any(|p| {
                    let hit = if horizontal {
                        self.dark(p, a)
                    } else {
                        self.dark(a, p)
                    };
                    n = if hit { n + 1 } else { 0 };
                    n >= MIN_RUN
                })
            };
            if qualifies {
                start.get_or_insert(a);
            } else if let Some(s) = start.take() {
                // Broad ink is not a thin separator candidate. No threshold
                // sweep or forced axis is introduced for missing ink.
                if a - s <= MAX_BAND {
                    bands.push(AxisBand {
                        start: s as u32,
                        end: a as u32,
                    });
                    if bands.len() > MAX_AXES {
                        return Err(Refusal::AxisLimit);
                    }
                }
            }
        }
        Ok(bands)
    }
    fn runs(
        &self,
        horizontal: bool,
        band: AxisBand,
        mut f: impl FnMut(usize, usize) -> bool,
    ) -> bool {
        let (_, _, lo, hi) = self.ranges(horizontal);
        let mut begin = None;
        for a in lo..=hi {
            if a != hi && self.along(horizontal, band, a) {
                begin.get_or_insert(a);
            } else if let Some(s) = begin.take() {
                if a - s >= MIN_RUN && f(s, a) {
                    return true;
                }
            }
        }
        false
    }
    fn anchored(&self, horizontal: bool, band: AxisBand, cross: &[AxisBand]) -> bool {
        self.runs(horizontal, band, |a, b| {
            let l = cross.partition_point(|x| x.center() < a);
            let r = cross.partition_point(|x| x.center() < b);
            r >= l + 2 && cross[r - 1].center() - cross[l].center() >= MIN_RUN
        })
    }
    fn edge(
        &self,
        horizontal: bool,
        axis: AxisBand,
        left: AxisBand,
        right: AxisBand,
    ) -> EdgeEvidence {
        let l = left.center();
        let r = right.center();
        if (l..=r).all(|p| self.along(horizontal, axis, p)) {
            EdgeEvidence::ContinuousInk
        } else if left.end < right.start
            && (left.end as usize..right.start as usize).all(|p| !self.along(horizontal, axis, p))
        {
            // Exclude perpendicular crossing strips from the clear test.
            EdgeEvidence::ClearCorridor
        } else {
            EdgeEvidence::Ambiguous
        }
    }
    fn dangling(&self, horizontal: bool, axes: &[AxisBand], cross: &[AxisBand]) -> bool {
        let lo = cross[0].start as usize;
        let hi = cross[cross.len() - 1].end as usize;
        axes.iter().any(|&band| {
            self.runs(horizontal, band, |a, b| {
                lo.saturating_sub(a) >= MIN_RUN || b.saturating_sub(hi) >= MIN_RUN
            })
        })
    }
}
fn ordered(axes: &[AxisBand]) -> bool {
    axes.len() >= 3
        && axes
            .windows(2)
            .all(|z| z[1].center() - z[0].center() >= MIN_RUN && z[0].end < z[1].start)
}
/// The region must be explicitly scoped by the caller. No page-layout or OCR
/// routing claim follows from a candidate. Only actual ink runs supply axes;
/// no inferred grid is possible if edges are partially visible or unclosed.
pub fn inspect(
    raster: Raster<'_>,
    region: PixelBox,
    budget: Budget<'_>,
) -> Result<TableEvidence, Refusal> {
    inspect_bound(raster, region, budget, None)
}

fn inspect_bound(
    raster: Raster<'_>,
    region: PixelBox,
    budget: Budget<'_>,
    source_digest: Option<&str>,
) -> Result<TableEvidence, Refusal> {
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
    let mut rows = src.axes(true, budget)?;
    let mut cols = src.axes(false, budget)?;
    // Finite pruning: every retained axis must have a real connected run
    // through two observed perpendicular axes. No fabricated axis insertion.
    loop {
        if rows.len() < 3 || cols.len() < 3 {
            return Err(Refusal::InsufficientAxes);
        }
        let lens = (rows.len(), cols.len());
        let mut kept = Vec::new();
        for a in rows {
            if budget.expired() {
                return Err(Refusal::Deadline);
            }
            if src.anchored(true, a, &cols) {
                kept.push(a);
            }
        }
        rows = kept;
        let mut kept = Vec::new();
        for a in cols {
            if budget.expired() {
                return Err(Refusal::Deadline);
            }
            if src.anchored(false, a, &rows) {
                kept.push(a);
            }
        }
        cols = kept;
        if lens == (rows.len(), cols.len()) {
            break;
        }
    }
    if !ordered(&rows) || !ordered(&cols) {
        return Err(Refusal::InsufficientAxes);
    }
    let (nr, nc) = (rows.len() - 1, cols.len() - 1);
    if nr * nc > MAX_CELLS {
        return Err(Refusal::AxisLimit);
    }
    let mut horizontal = Vec::with_capacity((nr + 1) * nc);
    for &row in &rows {
        if budget.expired() {
            return Err(Refusal::Deadline);
        }
        for x in cols.windows(2) {
            horizontal.push(src.edge(true, row, x[0], x[1]));
        }
    }
    let mut vertical = Vec::with_capacity(nr * (nc + 1));
    for y in rows.windows(2) {
        if budget.expired() {
            return Err(Refusal::Deadline);
        }
        for &col in &cols {
            vertical.push(src.edge(false, col, y[0], y[1]));
        }
    }
    let ink = |e| e == EdgeEvidence::ContinuousInk;
    let outer = (0..nc).all(|c| ink(horizontal[c]) && ink(horizontal[nr * nc + c]))
        && (0..nr).all(|r| ink(vertical[r * (nc + 1)]) && ink(vertical[r * (nc + 1) + nc]));
    let dangling = src.dangling(true, &rows, &cols) || src.dangling(false, &cols, &rows);
    let mut evidence = TableEvidence {
        region,
        raster_width: raster.width,
        raster_height: raster.height,
        raster_channels: raster.channels,
        raster_sha256: source_digest
            .map(str::to_owned)
            .unwrap_or_else(|| raster_digest(raster.pixels)),
        row_bands: rows,
        col_bands: cols,
        horizontal,
        vertical,
        disposition: Disposition::OpenOrDangling,
        spans: Vec::new(),
    };
    if budget.expired() {
        return Err(Refusal::Deadline);
    }
    if !outer || dangling {
        return Ok(evidence);
    }
    if evidence
        .horizontal
        .iter()
        .chain(&evidence.vertical)
        .any(|e| *e == EdgeEvidence::Ambiguous)
    {
        evidence.disposition = Disposition::AmbiguousEdge;
        return Ok(evidence);
    }
    let ys: Vec<_> = evidence
        .row_bands
        .iter()
        .map(|x| x.center() as u32)
        .collect();
    let xs: Vec<_> = evidence
        .col_bands
        .iter()
        .map(|x| x.center() as u32)
        .collect();
    let hb: Vec<_> = evidence.horizontal.iter().map(|&e| ink(e)).collect();
    let vb: Vec<_> = evidence.vertical.iter().map(|&e| ink(e)).collect();
    // Reuse the actual native observed-separator rectangular partition. Raster
    // uncertainty was resolved only to an explicit geometric hypothesis above.
    let Some(cells) = super::parser::raster_partition(&ys, &xs, &hb, &vb) else {
        evidence.disposition = Disposition::NonRectangular;
        return Ok(evidence);
    };
    evidence.spans = cells
        .into_iter()
        .map(|(r, c, rs, cs)| CellSpan {
            row_start: r,
            row_end: r + rs,
            col_start: c,
            col_end: c + cs,
            rect: PixelBox {
                left: xs[c],
                top: ys[r],
                right: xs[c + cs],
                bottom: ys[r + rs],
            },
        })
        .collect();
    evidence.disposition = Disposition::EnclosedCandidate;
    if budget.expired() {
        return Err(Refusal::Deadline);
    }
    Ok(evidence)
}

/// Apply observed geometry to already source-qualified recognized Cell values.
/// The caller must bind the recognized contents to the exact raster spans.
/// This intentionally does not call OCR, infer header roles, accept unknown
/// cells, or project a candidate as recognized table text.
pub fn assemble_qualified_cells(
    evidence: &TableEvidence,
    cells: Vec<crate::ast::Cell>,
) -> Option<crate::ast::Table> {
    if evidence.disposition != Disposition::EnclosedCandidate
        || cells.len() != evidence.spans.len()
        || cells.iter().any(|c| c.rowspan != 1 || c.colspan != 1)
    {
        return None;
    }
    let mut rows = vec![Vec::new(); evidence.row_bands.len() - 1];
    for (mut cell, span) in cells.into_iter().zip(&evidence.spans) {
        cell.rowspan = span.row_end.checked_sub(span.row_start)?;
        cell.colspan = span.col_end.checked_sub(span.col_start)?;
        rows.get_mut(span.row_start)?.push(cell);
    }
    Some(crate::ast::Table {
        rows,
        ..Default::default()
    })
}

impl TableEvidence {
    pub fn region(&self) -> PixelBox {
        self.region
    }
    pub fn row_bands(&self) -> &[AxisBand] {
        &self.row_bands
    }
    pub fn col_bands(&self) -> &[AxisBand] {
        &self.col_bands
    }
    pub fn horizontal(&self) -> &[EdgeEvidence] {
        &self.horizontal
    }
    pub fn vertical(&self) -> &[EdgeEvidence] {
        &self.vertical
    }
    pub fn disposition(&self) -> Disposition {
        self.disposition
    }
    pub fn spans(&self) -> &[CellSpan] {
        &self.spans
    }
    pub fn raster_sha256(&self) -> &str {
        &self.raster_sha256
    }
    /// Exact geometry/raster identity, including dimensions and channel count.
    pub(crate) fn matches_raster(&self, raster: &Raster<'_>) -> bool {
        self.raster_width == raster.width
            && self.raster_height == raster.height
            && self.raster_channels == raster.channels
            && (raster.width as usize)
                .checked_mul(raster.height as usize)
                .and_then(|n| n.checked_mul(raster.channels as usize))
                == Some(raster.pixels.len())
            && self.raster_sha256
                == apeiron::crypto::sha256::sha256(raster.pixels)
                    .iter()
                    .map(|v| format!("{v:02x}"))
                    .collect::<String>()
    }
    /// Typed raster geometry receipt, deliberately not a page/source-image
    /// provenance assertion. A full mount must bind the PDF object and CTM.
    pub fn receipt_term(&self) -> wirefold::codec::syntax::SyntaxTerm {
        use wirefold::codec::syntax::{Atom, SyntaxTerm as T};
        fn n(v: impl ToString) -> T {
            T::B(Atom::Num(v.to_string()))
        }
        fn text(v: &str) -> T {
            T::B(Atom::Str(v.into()))
        }
        fn list(v: impl IntoIterator<Item = T>) -> T {
            T::Fourth(v.into_iter().collect())
        }
        fn obj(v: impl IntoIterator<Item = (&'static str, T)>) -> T {
            T::Bu(v.into_iter().map(|(k, t)| (k.into(), t)).collect())
        }
        fn band(b: &AxisBand) -> T {
            list([n(b.start), n(b.end)])
        }
        fn rect(b: PixelBox) -> T {
            list([n(b.left), n(b.top), n(b.right), n(b.bottom)])
        }
        fn edge(e: &EdgeEvidence) -> T {
            text(match e {
                EdgeEvidence::ContinuousInk => "continuous_ink",
                EdgeEvidence::ClearCorridor => "clear_corridor_not_semantic_absence",
                EdgeEvidence::Ambiguous => "ambiguous",
            })
        }
        let cells = if self.disposition == Disposition::EnclosedCandidate {
            list(self.spans.iter().map(|s| {
                obj([
                    ("row_start", n(s.row_start)),
                    ("row_end", n(s.row_end)),
                    ("col_start", n(s.col_start)),
                    ("col_end", n(s.col_end)),
                    ("pixel_rect", rect(s.rect)),
                    ("recognized_text", T::Unknown),
                ])
            }))
        } else {
            T::Unknown
        };
        obj([
            ("schema", text("superdocuments.raster_table_geometry.v1")),
            ("raster_sha256", text(&self.raster_sha256)),
            ("raster_width", n(self.raster_width)),
            ("raster_height", n(self.raster_height)),
            ("raster_channels", n(self.raster_channels)),
            ("region", rect(self.region)),
            ("row_bands", list(self.row_bands.iter().map(band))),
            ("col_bands", list(self.col_bands.iter().map(band))),
            ("horizontal", list(self.horizontal.iter().map(edge))),
            ("vertical", list(self.vertical.iter().map(edge))),
            (
                "disposition",
                text(match self.disposition {
                    Disposition::EnclosedCandidate => "enclosed_geometry_candidate",
                    Disposition::OpenOrDangling => "open_or_dangling",
                    Disposition::AmbiguousEdge => "ambiguous_edge",
                    Disposition::NonRectangular => "non_rectangular",
                }),
            ),
            ("cell_spans", cells),
            ("source_pdf_binding", T::Unknown),
        ])
    }
}

fn raster_digest(pixels: &[u8]) -> String {
    apeiron::crypto::sha256::sha256(pixels)
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect()
}
mod region_discovery;
pub use region_discovery::{discover, RasterTableDiscovery, RegionCandidate};
