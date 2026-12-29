//! Shared document parsing and conversion APIs. Parsers return structured data first;
//! presentation and import policy belong to their callers.

pub mod arxiv_source;
pub mod ast;
pub mod bibtex;
pub mod citeproc;
pub mod convert_options;
pub mod doc;
#[cfg(feature = "docling")]
pub mod docling;
pub mod document;
pub mod email;
pub mod epub;
pub mod graph;
pub mod html;
pub mod ical;
pub mod latex;
pub mod markdown;
pub mod mathml;
pub(crate) mod mdwrite;
pub(crate) mod media;
pub mod odp;
pub mod odt;
pub(crate) mod ooxml;
pub mod pdf;
pub mod rst;
pub mod rtf;
#[cfg(feature = "serve")]
pub mod serve;
pub mod tex_text;
pub(crate) mod text_documents;
pub mod webvtt;
pub mod xlsx;
pub(crate) mod xmltree;

/// A parsed worksheet. `index` is zero-based in workbook order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worksheet {
    pub index: usize,
    /// Current Webfold-compatible display name (`Sheet N`). The workbook XML's human name
    /// resolution is a follow-up; callers can still select sheets deterministically by index.
    pub name: String,
    pub rows: Vec<Vec<String>>,
}
