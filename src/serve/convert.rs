//! The one conversion path: the HTTP handlers and the MCP tools both call the
//! functions here, and the contract test compares their output with the
//! library's in-process render.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::convert_options::{convert_bytes_with, ConvertOptions, Output};
use crate::serve::chunk::{Chunk, ChunkInput};
use crate::serve::error::ApiError;
use crate::serve::fetch::resolve_source;
use crate::serve::state::AppState;

/// A source description: `kind` plus that kind's fields (`url`, `path`, ...).
#[derive(Debug, Clone, Deserialize)]
pub struct SourceSpec {
    /// `http`, `file`, or a named follow-up kind.
    pub kind: String,
    /// The kind's fields.
    #[serde(flatten)]
    pub params: serde_json::Map<String, Value>,
}

/// The conversion options a request may set (the library's
/// [`ConvertOptions`], all optional).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConvertOptionsSpec {
    /// `markdown`, `docling-json` or `doctags`.
    pub output: Option<String>,
    /// Pretty-print DoclingDocument JSON.
    pub pretty: Option<bool>,
    /// OCR pages of a PDF with no text layer.
    pub ocr: Option<bool>,
    /// Tesseract language codes.
    pub ocr_languages: Option<String>,
    /// Maximum pages to OCR.
    pub ocr_max_pages: Option<u32>,
    /// Wall-clock budget for rendering and OCR.
    pub ocr_timeout_secs: Option<u64>,
    /// Tesseract processes at once.
    pub ocr_workers: Option<u32>,
    /// Override the input extension.
    pub extension: Option<String>,
}

impl ConvertOptionsSpec {
    /// Fold the request's fields onto the library defaults.
    pub fn to_options(&self) -> Result<ConvertOptions, ApiError> {
        let mut options = ConvertOptions::default();
        if let Some(output) = &self.output {
            options.output = output.parse::<Output>().map_err(ApiError::invalid)?;
        }
        if let Some(pretty) = self.pretty {
            options.pretty = pretty;
        }
        if let Some(ocr) = self.ocr {
            options.ocr = ocr;
        }
        if let Some(languages) = &self.ocr_languages {
            options.ocr_languages = languages.clone();
        }
        if let Some(pages) = self.ocr_max_pages {
            options.ocr_max_pages = pages;
        }
        if let Some(secs) = self.ocr_timeout_secs {
            options.ocr_timeout_secs = secs;
        }
        if let Some(workers) = self.ocr_workers {
            options.ocr_workers = workers;
        }
        if let Some(extension) = &self.extension {
            options.extension = Some(extension.clone());
        }
        Ok(options)
    }
}

/// `POST /v1/convert/source` and the MCP `convert` source form.
#[derive(Debug, Clone, Deserialize)]
pub struct ConvertSourceRequest {
    /// Where the document comes from.
    pub source: SourceSpec,
    /// Conversion options.
    #[serde(default)]
    pub options: ConvertOptionsSpec,
    /// Return a task id instead of waiting.
    #[serde(default, rename = "async")]
    pub asynchronous: bool,
    /// How long this synchronous request may wait (bounded by the setting).
    pub wait_secs: Option<u64>,
}

/// One document ready to convert.
#[derive(Debug, Clone)]
pub struct DocumentInput {
    /// The bytes.
    pub bytes: Vec<u8>,
    /// The name used for extension detection and provenance.
    pub filename: String,
    /// `http`, `file` or `upload`.
    pub source_kind: &'static str,
}

/// A finished conversion.
#[derive(Debug, Clone)]
pub struct Conversion {
    /// The rendered body, byte for byte the library's render.
    pub body: String,
    /// The body's media type.
    pub content_type: &'static str,
    /// Which output this is.
    pub output: Output,
    /// The document's name.
    pub filename: String,
    /// Where it came from.
    pub source_kind: &'static str,
    /// How long the render took.
    pub elapsed_ms: u128,
}

impl Conversion {
    /// The body's media type.
    pub fn content_type(output: Output) -> &'static str {
        match output {
            Output::Markdown => "text/markdown; charset=utf-8",
            Output::DoclingJson => "application/json",
            Output::Doctags => "text/plain; charset=utf-8",
        }
    }

    /// The metadata a synchronous response carries in headers.
    pub fn meta(&self) -> Value {
        json!({
            "output": self.output.as_str(),
            "filename": self.filename,
            "source_kind": self.source_kind,
            "elapsed_ms": self.elapsed_ms,
        })
    }
}

/// Convert one resolved document, enforcing the size and page caps first.
pub fn convert_document(
    state: &Arc<AppState>,
    document: DocumentInput,
    options: &ConvertOptionsSpec,
) -> Result<Conversion, ApiError> {
    let settings = &state.settings;
    let options = options.to_options()?;
    let started = Instant::now();
    if document.bytes.len() > settings.max_request_body_bytes {
        return Err(ApiError::body_too_large(
            settings.max_request_body_bytes,
            Some(document.bytes.len()),
        ));
    }
    let path = Path::new(&document.filename);
    let extension = options
        .extension
        .clone()
        .or_else(|| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase)
        })
        .unwrap_or_default();
    if extension == "pdf" && settings.max_pages > 0 {
        // A PDF's page count comes from a parse that only walks the page tree
        // (no Markdown render). Other formats have no cheap page count and are
        // one page here.
        let pages = pdf_pages(&document.bytes);
        if pages > settings.max_pages as usize {
            return Err(ApiError::page_limit_exceeded(pages, settings.max_pages));
        }
    }
    let body = if extension == "pdf" && options.ocr {
        crate::pdf::with_ocr_pdf_input(&document.bytes, |local| {
            convert_bytes_with(&options, local, &document.bytes)
        })
    } else {
        convert_bytes_with(&options, path, &document.bytes)
    }
    .map_err(|error| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "conversion_failed", error))?;
    // The per-result output cap: a render over it is refused with its named
    // code, never truncated (a silently cut render is wrong data). `0`
    // disables the cap, like `max_pages`.
    if settings.max_result_bytes > 0 && body.len() > settings.max_result_bytes {
        return Err(ApiError::result_limit_exceeded(
            body.len(),
            settings.max_result_bytes,
        ));
    }
    Ok(Conversion {
        body,
        content_type: Conversion::content_type(options.output),
        output: options.output,
        filename: document.filename,
        source_kind: document.source_kind,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

/// The page count of a PDF, from the page tree only (no Markdown render).
/// Falls back to one page when the parse fails (the conversion itself then
/// reports the parse error).
fn pdf_pages(bytes: &[u8]) -> usize {
    crate::pdf::parser::Document::parse(bytes)
        .map(|document| document.page_geometry().len())
        .unwrap_or(1)
}

/// Resolve a source description and convert it.
pub async fn convert_source(
    state: &Arc<AppState>,
    request: &ConvertSourceRequest,
) -> Result<Conversion, ApiError> {
    let source = resolve_source(state, &request.source.kind, &request.source.params).await?;
    convert_document(
        state,
        DocumentInput {
            bytes: source.bytes,
            filename: source.filename,
            source_kind: source.kind,
        },
        &request.options,
    )
}

/// `POST /v1/chunk/{token_limit}` and the MCP `chunk` tool.
#[derive(Debug, Clone, Deserialize)]
pub struct ChunkRequest {
    /// Where the document comes from (exactly one of `source` or `content`).
    pub source: Option<SourceSpec>,
    /// An uploaded document as text.
    pub content: Option<String>,
    /// The uploaded document's name.
    pub filename: Option<String>,
    /// Conversion options (the output is always Markdown for chunking).
    #[serde(default)]
    pub options: ConvertOptionsSpec,
    /// Whether chunks carry their heading (default: the setting).
    pub heading_context: Option<bool>,
}

/// The chunk response body.
#[derive(Debug, Clone)]
pub struct ChunkResponse {
    /// The limit in force.
    pub token_limit: u32,
    /// The chunks, in document order.
    pub chunks: Vec<Chunk>,
    /// The document's name.
    pub filename: String,
    /// How long conversion plus chunking took.
    pub elapsed_ms: u128,
}

impl ChunkResponse {
    /// The JSON body `POST /v1/chunk` returns.
    pub fn to_json(&self) -> Value {
        json!({
            "token_limit": self.token_limit,
            "filename": self.filename,
            "elapsed_ms": self.elapsed_ms,
            "chunks": self.chunks.iter().map(|chunk| json!({
                "index": chunk.index,
                "text": chunk.text,
                "heading": chunk.heading,
                "heading_path": chunk.heading_path,
            })).collect::<Vec<_>>(),
        })
    }
}

/// Convert the request's document to Markdown, then chunk it.
pub async fn chunk_request(
    state: &Arc<AppState>,
    request: &ChunkRequest,
    token_limit: Option<u32>,
) -> Result<ChunkResponse, ApiError> {
    let started = Instant::now();
    let settings = &state.settings;
    let limit = token_limit.unwrap_or(settings.chunk_token_limit);
    let heading_context = request
        .heading_context
        .unwrap_or(settings.chunk_heading_context);
    let mut options = request.options.clone();
    // Chunking composes over the Markdown projection.
    options.output = Some(Output::Markdown.as_str().to_string());
    let document = match (&request.source, &request.content) {
        (Some(_), Some(_)) => {
            return Err(ApiError::invalid(
                "give exactly one of `source` or `content`",
            ))
        }
        (None, None) => return Err(ApiError::invalid("give one of `source` or `content`")),
        (Some(source), None) => {
            let source = resolve_source(state, &source.kind, &source.params).await?;
            DocumentInput {
                bytes: source.bytes,
                filename: source.filename,
                source_kind: source.kind,
            }
        }
        (None, Some(content)) => DocumentInput {
            bytes: content.as_bytes().to_vec(),
            filename: request
                .filename
                .clone()
                .unwrap_or_else(|| "upload.md".to_string()),
            source_kind: "upload",
        },
    };
    let filename = document.filename.clone();
    let conversion = convert_document(state, document, &options)?;
    let chunks = state
        .engine
        .chunker
        .chunk(&ChunkInput {
            text: conversion.body,
            token_limit: limit,
            heading_context,
        })
        .map_err(|error| {
            if error.code == "chunker_not_wired" {
                ApiError::new(
                    StatusCode::NOT_IMPLEMENTED,
                    "chunker_not_wired",
                    error.message,
                )
            } else {
                ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, error.code, error.message)
            }
        })?;
    Ok(ChunkResponse {
        token_limit: limit,
        chunks,
        filename,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

/// The upload form shared by `/v1/convert/file` and the MCP `convert` tool's
/// document form.
#[derive(Debug, Clone)]
pub struct Upload {
    /// The document bytes.
    pub bytes: Vec<u8>,
    /// The client's file name.
    pub filename: String,
    /// Conversion options from the request.
    pub options: ConvertOptionsSpec,
}

/// Convert an uploaded document.
pub fn convert_upload(state: &Arc<AppState>, upload: Upload) -> Result<Conversion, ApiError> {
    convert_document(
        state,
        DocumentInput {
            bytes: upload.bytes,
            filename: upload.filename,
            source_kind: "upload",
        },
        &upload.options,
    )
}
