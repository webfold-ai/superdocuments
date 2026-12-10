//! The DoclingDocument contract: first-class export of superdocuments' parse
//! output as the document shape docling's integrations consume.
//!
//! * [`types`] is generated from the committed JSON Schema of
//!   `DoclingDocument` 1.13.0 (docling-core 2.110.0) by
//!   `benches/docling-contract/generate_rust.py`.
//! * [`export`] maps superdocuments' own models -- Markdown, the shared AST and
//!   the PDF `DocumentGraph` -- onto that contract, and serialises the Doctags
//!   linear form.
//! * [`labels`] is the closed label vocabulary read from docling-core, plus a
//!   structural validator.
//!
//! The schema and its provenance are committed under `benches/docling-contract/`.

pub mod export;
pub mod labels;
pub mod sha256;
pub mod types;

pub use export::{
    convert_bytes, convert_path, from_ast, from_graph, from_markdown, from_markdown_document,
    mimetype_for_extension, Builder, Origin, TextSpec,
};
pub use labels::{
    doc_item_labels, group_labels, is_content_layer, is_doc_item_label, is_group_label, validate,
    CONTENT_LAYERS, DOC_ITEM_LABELS_TXT, GROUP_LABELS_TXT,
};
pub use types::{
    DoclingDocument, GroupItem, GroupLabel, PageItem, PictureItem, ProvenanceItem, RefItem,
    TableCell, TableData, TableItem, TextItem, SCHEMA_NAME, SCHEMA_VERSION,
};
