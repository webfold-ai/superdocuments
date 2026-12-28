//! Opt-in, bounded page detector -> line recognizer -> native document graph.
//! Neither a detector nor a recognizer is shipped by this boundary.
use super::{page_profile, parse_pages, parser::NativeRaster};
use crate::graph::{BBox, DocumentGraph, Page, Region, RegionKind, Source, Span};
use std::{
    collections::BTreeSet,
    io,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PixelBox {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

#[derive(Clone, Copy)]
pub struct Budget<'a> {
    pub scope: &'a str,
    pub deadline: Instant,
}
impl Budget<'_> {
    pub fn expired(self) -> bool {
        Instant::now() >= self.deadline
    }
}

pub struct Raster<'a> {
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub pixels: &'a [u8],
}
pub struct LineRaster<'a> {
    page: Raster<'a>,
    rect: PixelBox,
}
impl<'a> LineRaster<'a> {
    pub fn rect(&self) -> PixelBox {
        self.rect
    }
    pub fn channels(&self) -> u8 {
        self.page.channels
    }
    /// Borrow each row without allocating or copying the page.
    pub fn rows(&self) -> impl Iterator<Item = &'a [u8]> + 'a {
        let stride = self.page.width as usize * self.page.channels as usize;
        let left = self.rect.left as usize * self.page.channels as usize;
        let right = self.rect.right as usize * self.page.channels as usize;
        let pixels = self.page.pixels;
        (self.rect.top as usize..self.rect.bottom as usize)
            .map(move |y| &pixels[y * stride + left..y * stride + right])
    }
}
/// A stage refused input or could not produce bounded output. No raw model/document payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageRefusal;
pub trait Detector {
    /// Identifies the exact configured model/revision; caller must verify its identity.
    fn identity(&self) -> &str;
    /// Return ordered, nonempty line boxes; empty output is an explicit refusal, not proof of blankness.
    fn detect(
        &mut self,
        raster: Raster<'_>,
        max_lines: usize,
        budget: Budget<'_>,
    ) -> Result<Vec<PixelBox>, StageRefusal>;
}
pub trait Recognizer {
    fn identity(&self) -> &str;
    fn recognize(
        &mut self,
        line: LineRaster<'_>,
        max_bytes: usize,
        budget: Budget<'_>,
    ) -> Result<String, StageRefusal>;
}
#[derive(Clone, Copy)]
pub struct Limits {
    pub pages: usize,
    pub pixels_per_page: usize,
    pub lines_per_page: usize,
    pub crop_pixels_per_page: usize,
    pub output_bytes: usize,
    pub timeout: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            pages: 128,
            pixels_per_page: 16_000_000,
            lines_per_page: 1024,
            crop_pixels_per_page: 32_000_000,
            output_bytes: 4 << 20,
            timeout: Duration::from_secs(30),
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    BornDigital,
    Recognized,
    Refused(&'static str),
}
#[derive(Debug, PartialEq)]
pub struct LineEvidence {
    pub page: u32,
    pub region: u32,
    pub source_sha256: String,
    pub raster_sha256: String,
    pub image_object: u32,
    pub image_generation: u16,
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub rect: PixelBox,
    pub page_bbox: BBox,
    pub detector: String,
    pub recognizer: String,
    pub scope: String,
}
pub struct Output {
    pub graph: DocumentGraph,
    pub pages: Vec<Status>,
    /// Native graph public source enum remains compatible. This paired evidence is authoritative;
    /// persist it with graph and status, not just the Markdown projection.
    pub evidence: Vec<LineEvidence>,
}
fn hex_sha(data: &[u8]) -> String {
    apeiron::crypto::sha256::sha256(data)
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect()
}
fn valid_id(x: &str) -> bool {
    !x.is_empty() && x.len() <= 256 && !x.chars().any(char::is_control)
}
fn raster(r: &NativeRaster) -> Raster<'_> {
    Raster {
        width: r.width,
        height: r.height,
        channels: r.channels,
        pixels: &r.pixels,
    }
}

/// The caller supplies an already authorized scope and trusted, resource-bounded model adapters.
/// Deadline is cooperative: an arbitrary callback cannot be forcibly interrupted by this library.
/// The graph never claims OCR success for an unsupported or partially recognized page.
pub fn extract_pdf_graph(
    bytes: &[u8],
    scope: &str,
    limits: Limits,
    mut detector: Option<&mut dyn Detector>,
    mut recognizer: Option<&mut dyn Recognizer>,
) -> io::Result<Output> {
    if !valid_id(scope)
        || limits.pages == 0
        || limits.pages > 2000
        || limits.pixels_per_page == 0
        || limits.pixels_per_page > 16_000_000
        || limits.lines_per_page == 0
        || limits.lines_per_page > 2048
        || limits.crop_pixels_per_page > 64_000_000
        || limits.output_bytes > 16 << 20
        || limits.timeout.is_zero()
        || limits.timeout > Duration::from_secs(3600)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "native OCR limits/scope",
        ));
    }
    let budget = Budget {
        scope,
        deadline: Instant::now() + limits.timeout,
    };
    if bytes.len() > super::MAX_PDF_BYTES || !bytes.starts_with(b"%PDF-") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "PDF size/header",
        ));
    }
    let source_sha256 = hex_sha(bytes);
    parse_pages(bytes, |doc| {
        let page_ids = doc.page_numbers();
        if page_ids.len() > limits.pages {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "page limit"));
        }
        let texts = doc.markdown_pages();
        let geometry = doc.page_geometry();
        if texts.len() != page_ids.len() || geometry.len() != texts.len() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "page alignment"));
        }
        let verdicts = page_profile::verdicts(&geometry, &texts);
        let mut result = Output {
            graph: DocumentGraph::new(),
            pages: Vec::new(),
            evidence: Vec::new(),
        };
        let mut remaining = limits.output_bytes;
        for (i, ((text, g), v)) in texts.into_iter().zip(geometry).zip(verdicts).enumerate() {
            let mut page = Page::new(v.page, g.width, g.height);
            if !text.is_empty() {
                let mut reg = Region::new(
                    RegionKind::Unknown,
                    Source::Native {
                        model: "superdocuments/pdf".into(),
                    },
                    0,
                );
                reg.push_text(text);
                page.push_region(reg);
            }
            let status = if v.reason.is_none() {
                Status::BornDigital
            } else {
                let attempt = (|| {
                    if budget.expired() {
                        return Err("deadline");
                    }
                    let det = detector.as_deref_mut().ok_or("no_detector")?;
                    let rec = recognizer.as_deref_mut().ok_or("no_recognizer")?;
                    let det_id = det.identity().to_owned();
                    let rec_id = rec.identity().to_owned();
                    if !valid_id(&det_id) || !valid_id(&rec_id) {
                        return Err("model_identity");
                    }
                    let r = doc.native_raster(page_ids[i], limits.pixels_per_page)?;
                    if budget.expired() {
                        return Err("deadline");
                    }
                    let boxes = det
                        .detect(raster(&r), limits.lines_per_page, budget)
                        .map_err(|_| "detector_failed")?;
                    if budget.expired() {
                        return Err("deadline");
                    }
                    if boxes.is_empty() || boxes.len() > limits.lines_per_page {
                        return Err("line_count");
                    }
                    let mut seen = BTreeSet::new();
                    let mut crop = 0usize;
                    for b in &boxes {
                        if b.left >= b.right
                            || b.top >= b.bottom
                            || b.right > r.width
                            || b.bottom > r.height
                            || !seen.insert(*b)
                        {
                            return Err("invalid_line_box");
                        }
                        crop = crop
                            .checked_add((b.right - b.left) as usize * (b.bottom - b.top) as usize)
                            .filter(|v| *v <= limits.crop_pixels_per_page)
                            .ok_or("crop_limit")?;
                    }
                    let digest = hex_sha(&r.pixels);
                    let mut local = Vec::new();
                    let mut evidence = Vec::new();
                    let mut available = remaining;
                    for b in boxes {
                        if budget.expired() {
                            return Err("deadline");
                        }
                        let text = rec
                            .recognize(
                                LineRaster {
                                    page: raster(&r),
                                    rect: b,
                                },
                                available,
                                budget,
                            )
                            .map_err(|_| "recognizer_failed")?;
                        if budget.expired() {
                            return Err("deadline");
                        }
                        if text.trim().is_empty() || text.contains(['\r', '\n']) {
                            return Err("invalid_line_text");
                        }
                        available = available.checked_sub(text.len()).ok_or("output_limit")?;
                        let [a, _, _, d, e, f] = r.ctm;
                        let bbox = BBox {
                            x: e + a * b.left as f64 / r.width as f64,
                            y: f + d * (r.height - b.bottom) as f64 / r.height as f64,
                            width: a * (b.right - b.left) as f64 / r.width as f64,
                            height: d * (b.bottom - b.top) as f64 / r.height as f64,
                        };
                        let order = (page.regions.len() + local.len()) as u32;
                        let mut reg = Region::new(
                            RegionKind::Unknown,
                            Source::External {
                                description: "native OCR line; see paired provenance".into(),
                            },
                            order,
                        )
                        .with_bbox(bbox);
                        reg.spans.push(Span {
                            text,
                            bbox: Some(bbox),
                            cell: None,
                        });
                        evidence.push(LineEvidence {
                            page: v.page,
                            region: order,
                            source_sha256: source_sha256.clone(),
                            raster_sha256: digest.clone(),
                            image_object: r.object,
                            image_generation: r.generation,
                            width: r.width,
                            height: r.height,
                            channels: r.channels,
                            rect: b,
                            page_bbox: bbox,
                            detector: det_id.clone(),
                            recognizer: rec_id.clone(),
                            scope: scope.into(),
                        });
                        local.push(reg);
                    }
                    remaining = available;
                    page.regions.extend(local);
                    result.evidence.extend(evidence);
                    Ok(())
                })();
                match attempt {
                    Ok(()) => Status::Recognized,
                    Err(e) => Status::Refused(e),
                }
            };
            for reg in &page.regions {
                *result
                    .graph
                    .source_counts
                    .entry(reg.source.label())
                    .or_insert(0) += 1;
            }
            result.graph.push_page(page);
            result.pages.push(status);
        }
        Ok(result)
    })?
}

impl Output {
    /// A single receipt binding the native graph to page dispositions and line evidence.
    /// The pinned Wirefold universal syntax codec gives callers deterministic binary transport.
    /// This receipt is evidence, not a signature or tenant authorization proof.
    pub fn receipt_term(
        &self,
    ) -> Result<wirefold::codec::syntax::SyntaxTerm, wirefold::codec::syntax::SyntaxError> {
        use serde_json::json;
        use wirefold::codec::syntax::{parse_surface, Surface};
        let pages: Vec<_> = self
            .pages
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let (status, reason) = match s {
                    Status::BornDigital => ("born_digital", None),
                    Status::Recognized => ("recognized", None),
                    Status::Refused(reason) => ("refused", Some(*reason)),
                };
                json!({"page":i+1,"status":status,"reason":reason})
            })
            .collect();
        let lines:Vec<_>=self.evidence.iter().map(|l|json!({
            "page":l.page,"region":l.region,"source_sha256":l.source_sha256,"raster_sha256":l.raster_sha256,
            "image_object":l.image_object,"image_generation":l.image_generation,"width":l.width,"height":l.height,"channels":l.channels,
            "pixel_rect":[l.rect.left,l.rect.top,l.rect.right,l.rect.bottom],
            "point_bbox":[l.page_bbox.x,l.page_bbox.y,l.page_bbox.width,l.page_bbox.height],
            "detector":l.detector,"recognizer":l.recognizer,"scope":l.scope
        })).collect();
        let graph = self.graph.to_json();
        parse_surface(Surface::Json,&json!({
            "schema":"superdocuments.native-ocr.receipt.v1","graph_sha256":hex_sha(graph.as_bytes()),
            "pages":pages,"lines":lines
        }).to_string())
    }
}

// Source-admission entry. Existing default graph path remains unchanged.
mod table_cells;
mod table_ownership;
pub use table_cells::{ObservedCellLine, TableCellReadout, TableReadoutStatus};

/// PDF identity and geometry shared by explicitly scoped readout and automatic
/// region discovery. Only the existing admitted direct-raster parser creates it.
struct SourceRasterBinding {
    source_sha256: String,
    page: u32,
    page_object: u32,
    image_object: u32,
    image_generation: u16,
    width: u32,
    height: u32,
    channels: u8,
    ctm: [f64; 6],
    scope: String,
}
impl SourceRasterBinding {
    fn point_bbox(&self, b: PixelBox) -> Option<BBox> {
        if b.left >= b.right || b.top >= b.bottom || b.right > self.width || b.bottom > self.height
        {
            return None;
        }
        let [a, _, _, d, e, f] = self.ctm;
        Some(BBox {
            x: e + a * b.left as f64 / self.width as f64,
            y: f + d * (self.height - b.bottom) as f64 / self.height as f64,
            width: a * (b.right - b.left) as f64 / self.width as f64,
            height: d * (b.bottom - b.top) as f64 / self.height as f64,
        })
    }
    fn receipt_fields(&self) -> Vec<(String, wirefold::codec::syntax::SyntaxTerm)> {
        use wirefold::codec::syntax::{Atom, SyntaxTerm as T};
        fn num(v: impl ToString) -> T {
            T::B(Atom::Num(v.to_string()))
        }
        let txt = |v: &str| T::B(Atom::Str(v.into()));
        vec![
            ("source_sha256".into(), txt(&self.source_sha256)),
            ("page".into(), num(self.page)),
            ("page_object".into(), num(self.page_object)),
            ("image_object".into(), num(self.image_object)),
            ("image_generation".into(), num(self.image_generation)),
            ("width".into(), num(self.width)),
            ("height".into(), num(self.height)),
            ("channels".into(), num(self.channels)),
            (
                "ctm".into(),
                T::Fourth(self.ctm.iter().map(|v| num(*v)).collect()),
            ),
            ("scope".into(), txt(&self.scope)),
        ]
    }
}
/// Source-bound observations from a direct, actually admitted PDF raster.
/// This is not a recognized DocumentGraph table; even observed cell lines have
/// unknown completeness. The original graph/projections are never rewritten.
pub struct SourceBoundTableReadout {
    binding: SourceRasterBinding,
    readout: TableCellReadout,
}
impl SourceBoundTableReadout {
    pub fn readout(&self) -> &TableCellReadout {
        &self.readout
    }
    pub fn page(&self) -> u32 {
        self.binding.page
    }
    pub fn source_sha256(&self) -> &str {
        &self.binding.source_sha256
    }
    /// Map qualified source raster edges to PDF points, not a glyph ink bbox.
    pub fn point_bbox(&self, b: PixelBox) -> Option<BBox> {
        self.binding.point_bbox(b)
    }
    /// The outer receipt adds PDF source identity and point boxes to the
    /// raster-only readout. Unknown cell completeness remains Unknown.
    pub fn receipt_term(&self) -> wirefold::codec::syntax::SyntaxTerm {
        use wirefold::codec::syntax::{Atom, SyntaxTerm as T};
        let txt = |v: &str| T::B(Atom::Str(v.into()));
        fn num(v: impl ToString) -> T {
            T::B(Atom::Num(v.to_string()))
        }
        fn point(v: Option<BBox>) -> T {
            match v {
                Some(b) => T::Fourth(vec![num(b.x), num(b.y), num(b.width), num(b.height)]),
                None => T::Unknown,
            }
        }
        let cells = if self.readout.geometry().disposition()
            == super::raster_table_topology::Disposition::EnclosedCandidate
        {
            T::Fourth(
                self.readout
                    .geometry()
                    .spans()
                    .iter()
                    .zip(self.readout.observed_lines())
                    .map(|(span, lines)| {
                        T::Bu(vec![
                            ("cell_point_rect".into(), point(self.point_bbox(span.rect))),
                            (
                                "observed_line_point_rects".into(),
                                match lines {
                                    Some(lines) => T::Fourth(
                                        lines
                                            .iter()
                                            .map(|l| point(self.point_bbox(l.rect)))
                                            .collect(),
                                    ),
                                    None => T::Unknown,
                                },
                            ),
                            ("cell_content_complete".into(), T::Unknown),
                        ])
                    })
                    .collect(),
            )
        } else {
            T::Unknown
        };
        let mut fields = vec![(
            "schema".into(),
            txt("superdocuments.pdf_raster_table_readout.v1"),
        )];
        fields.extend(self.binding.receipt_fields());
        fields.push(("readout".into(), self.readout.receipt_term()));
        fields.push(("cell_point_evidence".into(), cells));
        T::Bu(fields)
    }
}
/// Geometry only, source-bound automatic component discovery. No OCR stage
/// is invoked and no graph or table content is promoted.
pub struct SourceBoundTableDiscovery {
    binding: SourceRasterBinding,
    discovery: super::raster_table_topology::RasterTableDiscovery,
}
impl SourceBoundTableDiscovery {
    pub fn discovery(&self) -> &super::raster_table_topology::RasterTableDiscovery {
        &self.discovery
    }
    pub fn page(&self) -> u32 {
        self.binding.page
    }
    pub fn source_sha256(&self) -> &str {
        &self.binding.source_sha256
    }
    pub fn point_bbox(&self, b: PixelBox) -> Option<BBox> {
        self.binding.point_bbox(b)
    }
    pub fn receipt_term(&self) -> wirefold::codec::syntax::SyntaxTerm {
        use wirefold::codec::syntax::{Atom, SyntaxTerm as T};
        fn n(v: impl ToString) -> T {
            T::B(Atom::Num(v.to_string()))
        }
        let mut fields = vec![(
            "schema".into(),
            T::B(Atom::Str(
                "superdocuments.pdf_raster_table_discovery.v1".into(),
            )),
        )];
        fields.extend(self.binding.receipt_fields());
        fields.push(("discovery".into(), self.discovery.receipt_term()));
        fields.push((
            "candidate_point_rects".into(),
            T::Fourth(
                self.discovery
                    .candidates()
                    .iter()
                    .map(|c| match self.point_bbox(c.region()) {
                        Some(b) => T::Fourth(vec![n(b.x), n(b.y), n(b.width), n(b.height)]),
                        None => T::Unknown,
                    })
                    .collect(),
            ),
        ));
        T::Bu(fields)
    }
}
fn with_source_table_raster<T>(
    bytes: &[u8],
    page: u32,
    scope: &str,
    limits: Limits,
    read: impl FnOnce(&NativeRaster, SourceRasterBinding, Budget<'_>) -> io::Result<T>,
) -> io::Result<T> {
    if !valid_id(scope)
        || page == 0
        || limits.pages == 0
        || limits.pages > 2000
        || limits.pixels_per_page == 0
        || limits.pixels_per_page > 16_000_000
        || limits.lines_per_page == 0
        || limits.lines_per_page > 2048
        || limits.crop_pixels_per_page > 64_000_000
        || limits.output_bytes > 16 << 20
        || limits.timeout.is_zero()
        || limits.timeout > Duration::from_secs(3600)
        || bytes.len() > super::MAX_PDF_BYTES
        || !bytes.starts_with(b"%PDF-")
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "native table limits/scope/PDF",
        ));
    }
    let budget = Budget {
        scope,
        deadline: Instant::now() + limits.timeout,
    };
    let source_sha256 = hex_sha(bytes);
    parse_pages(bytes, |doc| {
        let ids = doc.page_numbers();
        if ids.len() > limits.pages {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "page limit"));
        }
        let page_object = *ids
            .get(page as usize - 1)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "page missing"))?;
        if budget.expired() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "deadline"));
        }
        let r = doc
            .native_raster(page_object, limits.pixels_per_page)
            .map_err(|reason| io::Error::new(io::ErrorKind::Unsupported, reason))?;

        let binding = SourceRasterBinding {
            source_sha256,
            page,
            page_object,
            image_object: r.object,
            image_generation: r.generation,
            width: r.width,
            height: r.height,
            channels: r.channels,
            ctm: r.ctm,
            scope: scope.into(),
        };
        read(&r, binding, budget)
    })?
}

/// Explicitly requested, source-bound raster table region. Existing PDF
/// direct-image paint/transform/decoder admission is not weakened; no fallback
/// to arbitrary embedded images or generic graph/Markdown projection.
/// Detector lines provably disjoint from the outer rules are ignored; any line
/// intersecting the table must be qualified to exactly one cell. This is
/// not a claim that the detector found every line or that every cell is empty.
pub fn extract_pdf_table_readout(
    bytes: &[u8],
    page: u32,
    region: PixelBox,
    scope: &str,
    limits: Limits,
    detector: &mut dyn Detector,
    recognizer: &mut dyn Recognizer,
) -> io::Result<SourceBoundTableReadout> {
    with_source_table_raster(bytes, page, scope, limits, |r, binding, budget| {
        let geometry =
            super::raster_table_topology::inspect(raster(r), region, budget).map_err(|reason| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("raster table geometry: {reason:?}"),
                )
            })?;
        let readout = table_cells::read_table_candidate(
            raster(r),
            geometry,
            detector,
            recognizer,
            limits,
            budget,
        );
        Ok(SourceBoundTableReadout { binding, readout })
    })
}

/// Discover distinct source-connected table-region geometry on an admitted
/// page raster, using the same parser/paint/CTM admission as explicit readout.
/// The caller may later qualify candidate content; no table recall is claimed.
pub fn discover_pdf_table_regions(
    bytes: &[u8],
    page: u32,
    region: PixelBox,
    scope: &str,
    limits: Limits,
) -> io::Result<SourceBoundTableDiscovery> {
    with_source_table_raster(bytes, page, scope, limits, |r, binding, budget| {
        let discovery = super::raster_table_topology::discover(raster(r), region, budget).map_err(
            |reason| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("raster table discovery: {reason:?}"),
                )
            },
        )?;
        Ok(SourceBoundTableDiscovery { binding, discovery })
    })
}

#[cfg(test)]
mod source_table_discovery_binding_tests {
    use super::*;
    #[test]
    fn shared_binding_preserves_point_geometry_and_unknown_completion() {
        let mut p = vec![255u8; 160 * 160];
        for y in 16..=144 {
            for x in 16..=144 {
                if [16, 80, 144].contains(&y) || [16, 80, 144].contains(&x) {
                    p[y * 160 + x] = 0;
                }
            }
        }
        let discovery = super::super::raster_table_topology::discover(
            Raster {
                width: 160,
                height: 160,
                channels: 1,
                pixels: &p,
            },
            PixelBox {
                left: 0,
                top: 0,
                right: 160,
                bottom: 160,
            },
            Budget {
                scope: "fixture",
                deadline: Instant::now() + Duration::from_secs(5),
            },
        )
        .unwrap();
        let out = SourceBoundTableDiscovery {
            binding: SourceRasterBinding {
                source_sha256: "synthetic-binding".into(),
                page: 1,
                page_object: 3,
                image_object: 4,
                image_generation: 0,
                width: 160,
                height: 160,
                channels: 1,
                ctm: [320., 0., 0., 320., 0., 0.],
                scope: "fixture".into(),
            },
            discovery,
        };
        assert_eq!(
            out.point_bbox(PixelBox {
                left: 16,
                top: 16,
                right: 145,
                bottom: 145
            }),
            Some(BBox::new(32., 30., 258., 258.))
        );
        assert_eq!(out.discovery().candidates().len(), 1);
        use wirefold::codec::syntax::{cerealize_term, decerealize_term, Atom, SyntaxTerm as T};
        let term = out.receipt_term();
        assert_eq!(decerealize_term(&cerealize_term(&term)).unwrap(), term);
        let T::Bu(fields) = term else { panic!() };
        assert_eq!(
            fields.iter().find(|x| x.0 == "image_object").unwrap().1,
            T::B(Atom::Num("4".into()))
        );
        let T::Bu(inner) = &fields.iter().find(|x| x.0 == "discovery").unwrap().1 else {
            panic!()
        };
        assert_eq!(
            inner
                .iter()
                .find(|x| x.0 == "table_content_complete")
                .unwrap()
                .1,
            T::Unknown
        );
    }
}
