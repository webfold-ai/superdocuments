//! Born-digital graph and pre-layout source evidence from the same immutable bytes.
use super::{from_native_markdown, write_json_number, write_json_string, DocumentGraph};
use crate::pdf::parser::{Document, NativePagePaintEvidence, NativeTextRun, NativeTextRunError};
use std::fmt::Write as _;

/// An opt-in native page projection. Source runs are page-local observations,
/// not claims that a run corresponds to a particular coalesced graph span.
/// Neither graph spans nor source placements are ink bounding boxes.
#[derive(Debug, Clone, PartialEq)]
pub struct NativePdfPageEvidence {
    source_sha256: [u8; 32],
    page: u32,
    graph: DocumentGraph,
    runs: Vec<NativeTextRun>,
    paint: NativePagePaintEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativePdfPageEvidenceError {
    SourceBudget,
    Parse,
    Runs(NativeTextRunError),
    ProjectionBudget,
    ProjectionScope,
}

impl NativePdfPageEvidence {
    pub fn source_sha256(&self) -> [u8; 32] {
        self.source_sha256
    }
    pub fn page(&self) -> u32 {
        self.page
    }
    pub fn graph(&self) -> &DocumentGraph {
        &self.graph
    }
    pub fn source_runs(&self) -> &[NativeTextRun] {
        &self.runs
    }
    /// Direct observed paint, not visible pixels or certified viewport.
    pub fn paint_evidence(&self) -> &NativePagePaintEvidence {
        &self.paint
    }

    /// Explicit envelope for consumers that need provenance without changing
    /// the existing graph serialization or attaching an unverified span box.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"kind\":\"native-pdf-page-evidence-v1\",\"source_sha256\":\"");
        for b in self.source_sha256 {
            let _ = write!(out, "{b:02x}");
        }
        let _ = write!(
            out,
            "\",\"source_page\":{},\"native_text_only\":true,\"paint\":{{\"page_object\":{},\"decoded_content_bytes\":{},\"tokens\":{},\"vector_paint_ops\":{},\"curve_ops\":{},\"text_show_ops\":{},\"clip_ops\":{},\"shading_ops\":{},\"direct_image_ops\":{},\"unresolved_xobject_ops\":{},\"inline_image_encountered\":{},\"scan_complete\":{}}},\"source_runs\":[",
            self.page,self.paint.page_object,self.paint.decoded_content_bytes,self.paint.tokens,self.paint.vector_paint_ops,self.paint.curve_ops,self.paint.text_show_ops,self.paint.clip_ops,self.paint.shading_ops,self.paint.direct_image_ops,self.paint.unresolved_xobject_ops,self.paint.inline_image_encountered,self.paint.scan_complete
        );
        for (i, r) in self.runs.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"ordinal\":{},\"mapped\":{},\"text\":",
                r.ordinal, r.mapped
            );
            write_json_string(&mut out, &r.text);
            out.push_str(",\"graph_span_ref\":null,\"ink_bbox\":null,\"placement\":");
            if let Some(p) = r.placement {
                out.push_str("{\"frame\":\"pdf-user-space-before-display\",\"x\":");
                write_json_number(&mut out, p.x);
                out.push_str(",\"baseline_y\":");
                write_json_number(&mut out, p.baseline_y);
                let _ = write!(out, ",\"explicit_x\":{},\"font_size\":", p.explicit_x);
                write_json_number(&mut out, p.font_size);
                out.push_str(",\"text_rise\":");
                write_json_number(&mut out, p.text_rise);
                out.push_str(",\"vertical_em\":");
                write_json_number(&mut out, p.vertical_em);
                out.push('}');
            } else {
                out.push_str("null");
            }
            out.push('}');
        }
        out.push_str("],\"graph\":");
        out.push_str(&self.graph.to_json());
        out.push('}');
        out
    }
}

/// Build one page with existing native markdown-to-graph semantics, retaining
/// source text-run evidence from the same parser and exact PDF bytes. This is
/// not OCR or complete document coverage; a page without native text may be
/// empty. Page sizes are unknown here rather than the legacy letter fallback.
/// Bounds constrain source input, captured run records/decoded bytes and the
/// selected markdown page; they are not a complete PDF parser resource budget.
pub fn from_native_pdf_page_evidence(
    bytes: &[u8],
    page: u32,
    max_runs: usize,
    max_bytes: usize,
) -> Result<NativePdfPageEvidence, NativePdfPageEvidenceError> {
    if bytes.is_empty() || bytes.len() > 64 * 1024 * 1024 {
        return Err(NativePdfPageEvidenceError::SourceBudget);
    }
    let document = Document::parse(bytes).map_err(|_| NativePdfPageEvidenceError::Parse)?;
    let (prepared, runs, paint) = document
        .prepare_layout_capture(page as usize, max_runs, max_bytes)
        .map_err(NativePdfPageEvidenceError::Runs)?;
    let pages = prepared.markdown_pages(None);
    let md = page
        .checked_sub(1)
        .and_then(|i| pages.get(i as usize))
        .ok_or(NativePdfPageEvidenceError::ProjectionScope)?;
    if md.len() > max_bytes {
        return Err(NativePdfPageEvidenceError::ProjectionBudget);
    }
    let marked = format!("<!-- page {page} -->\n{md}");
    let mut graph = from_native_markdown(
        &marked,
        concat!("superdocuments-", env!("CARGO_PKG_VERSION")),
    );
    if graph.pages.len() != 1 || graph.pages[0].number != page {
        return Err(NativePdfPageEvidenceError::ProjectionScope);
    }
    graph.pages[0].width_pts = 0.;
    graph.pages[0].height_pts = 0.;
    Ok(NativePdfPageEvidence {
        source_sha256: apeiron::crypto::sha256::sha256(bytes),
        page,
        graph,
        runs,
        paint,
    })
}
