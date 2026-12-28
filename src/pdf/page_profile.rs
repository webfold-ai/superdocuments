//! Page-level OCR routing.
//!
//! A PDF page needs OCR when its native text cannot be the page's content:
//!
//! * [`OcrReason::NoText`]: the page has no alphanumeric native text at all (an image-only page or
//!   a blank page), or
//! * [`OcrReason::ScannedImage`]: images cover at least [`SCANNED_MIN_IMAGE_COVERAGE`] of the page
//!   and the native text is sparse for the page's size, fewer than
//!   [`SCANNED_MAX_CHARS_PER_1000_PT2`] alphanumeric characters per 1000 square points (about 200
//!   on A4). That is what a scan carrying a one-line stamp, header or page number looks like: the
//!   stamp is real text but it is not the page.
//!
//! A page with a crest or logo (small image coverage) or with a full publisher text layer is never
//! flagged, however many images it holds. The rule needs no OCR engine; it reads the page geometry,
//! the images painted by the page's own content stream and the native text extraction.

use super::parser::PageGeometry;
use std::io;

/// Images must cover at least this share of the page area for the page to count as a scan.
pub const SCANNED_MIN_IMAGE_COVERAGE: f64 = 0.5;
/// A scanned page's native text is "sparse" below this many alphanumeric characters per 1000 pt².
pub const SCANNED_MAX_CHARS_PER_1000_PT2: f64 = 0.4;
/// Below this many alphanumeric characters, a page's native text is a stamp, header or page number
/// rather than content ("Fuzzy Scanned Page" is 16). The ceiling is deliberately low: the `/Stamp`
/// fixture text in `tests/pdf_page_rule.rs` is 54 characters and pages carrying it stay out of OCR
/// unless their image really does dominate the page.
pub const STAMP_MAX_CHARS: usize = 32;
/// A scan placed with margins covers less of the MediaBox than [`SCANNED_MIN_IMAGE_COVERAGE`]; a
/// quarter of the page painted by an image is already more than any crest or logo, which is a few
/// percent. Deliberately above the 7 %-ish crest case and below the 49 % page the rule keeps out.
pub const MARGINED_SCAN_MIN_IMAGE_COVERAGE: f64 = 0.25;

/// Why a page was routed to OCR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OcrReason {
    /// No alphanumeric native text on the page.
    NoText,
    /// Image-dominated page whose native text (a stamp, header or caption) is sparse for its size.
    ScannedImage,
}

/// The routing facts and verdict for one page (numbered from 1, in extraction order).
#[derive(Clone, Debug, PartialEq)]
pub struct PageOcrVerdict {
    pub page: u32,
    /// Alphanumeric characters of native text, not counting image placeholders.
    pub text_chars: usize,
    /// Share of the page area covered by images (0.0..=1.0).
    pub image_coverage: f64,
    /// Native alphanumeric characters per 1000 pt² of page area.
    pub text_density: f64,
    pub reason: Option<OcrReason>,
}

/// Alphanumeric characters of a page's native Markdown, ignoring image placeholder lines.
pub(crate) fn native_text_chars(markdown: &str) -> usize {
    markdown
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("![]("))
        .map(|l| l.chars().filter(|c| c.is_alphanumeric()).count())
        .sum()
}

/// The page rule on its own inputs.
pub fn classify_page(text_chars: usize, geometry: &PageGeometry) -> Option<OcrReason> {
    if text_chars == 0 {
        return Some(OcrReason::NoText);
    }
    let density = text_density(text_chars, geometry);
    let dominates = geometry.image_coverage >= SCANNED_MIN_IMAGE_COVERAGE
        && density < SCANNED_MAX_CHARS_PER_1000_PT2;
    // A scan placed with margins: a quarter of the page is an image and the only text is a stamp.
    let margined = geometry.image_coverage >= MARGINED_SCAN_MIN_IMAGE_COVERAGE
        && text_chars <= STAMP_MAX_CHARS;
    (dominates || margined).then_some(OcrReason::ScannedImage)
}

fn text_density(text_chars: usize, geometry: &PageGeometry) -> f64 {
    text_chars as f64 / (geometry.width * geometry.height / 1000.0)
}

/// Verdicts for every page, from the pages' native Markdown and geometry (same order).
pub(crate) fn verdicts(geometry: &[PageGeometry], page_texts: &[String]) -> Vec<PageOcrVerdict> {
    page_texts
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let text_chars = native_text_chars(text);
            // A page whose geometry is missing has no image evidence: only NoText applies.
            let g = geometry.get(i).copied().unwrap_or(PageGeometry {
                width: 612.0,
                height: 792.0,
                image_coverage: 0.0,
            });
            PageOcrVerdict {
                page: i as u32 + 1,
                text_chars,
                image_coverage: g.image_coverage,
                text_density: text_density(text_chars, &g),
                reason: classify_page(text_chars, &g),
            }
        })
        .collect()
}

/// Per-page OCR verdicts of a PDF held in memory (native parse only; no OCR is run).
pub fn page_ocr_verdicts(bytes: &[u8]) -> io::Result<Vec<PageOcrVerdict>> {
    let (pages, geometry) = super::pages_and_geometry(bytes)?;
    Ok(verdicts(&geometry, &pages))
}

/// The 1-based numbers of the pages the page rule routes to OCR.
pub fn pages_needing_ocr(bytes: &[u8]) -> io::Result<Vec<u32>> {
    Ok(page_ocr_verdicts(bytes)?
        .into_iter()
        .filter(|v| v.reason.is_some())
        .map(|v| v.page)
        .collect())
}

/// Whether a direct-image-only OCR backend can represent all observed page paint.
/// No variant asserts that the page contains text or that rendering is ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WholePageOcrCapability {
    /// Observed paint requires whole-page compositing, beyond embedded-image OCR.
    WholePageCompositorRequired,
    /// The only observed painting is one direct image; transforms, masks, coverage,
    /// decoding, and full-page equivalence still require separate qualification.
    UnverifiedSingleImage,
    /// No direct paint was observed; not a proof of an empty visible page.
    NoPaintObserved,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageOcrSourceEvidence {
    pub verdict: PageOcrVerdict,
    pub paint: super::parser::NativePagePaintEvidence,
    pub whole_page_ocr: WholePageOcrCapability,
}

/// Opt-in source diagnostic from the same native parse and existing page rules.
/// Do not automatically route vector art to OCR, claim outlines are characters,
/// or discard source text on baseline geometry. Existing extraction is unchanged.
pub fn inspect_page_ocr_source(
    bytes: &[u8],
    page: usize,
    max_decoded_bytes: usize,
    max_tokens: usize,
) -> io::Result<PageOcrSourceEvidence> {
    super::parse_pages(bytes, |doc| {
        let paint = doc
            .native_page_paint_evidence(page, max_decoded_bytes, max_tokens)
            .map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidData, format!("source paint: {e:?}"))
            })?;
        let pages = doc.markdown_pages();
        let geometry = doc.page_geometry();
        let verdict = page
            .checked_sub(1)
            .and_then(|i| verdicts(&geometry, &pages).get(i).cloned())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "page missing"))?;
        let whole_page_ocr = if !paint.scan_complete
            || paint.vector_paint_ops > 0
            || paint.text_show_ops > 0
            || paint.clip_ops > 0
            || paint.shading_ops > 0
            || paint.unresolved_xobject_ops > 0
            || paint.direct_image_ops > 1
        {
            WholePageOcrCapability::WholePageCompositorRequired
        } else if paint.direct_image_ops == 1 {
            WholePageOcrCapability::UnverifiedSingleImage
        } else {
            WholePageOcrCapability::NoPaintObserved
        };
        Ok(PageOcrSourceEvidence {
            verdict,
            paint,
            whole_page_ocr,
        })
    })?
}
