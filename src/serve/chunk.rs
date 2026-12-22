//! The chunking composition point.
//!
//! `POST /v1/chunk/{token_limit}` and the MCP `chunk` tool are defined over
//! [`Chunker`], not over a concrete chunker, and compose through the same
//! [`crate::serve::convert::chunk_request`]. The production binding is
//! [`LibraryChunker`]: the library's heading-aware chunker (Orca item 369)
//! over the Markdown projection the conversion path produces - there is no
//! second chunk implementation in the service. A build without the `docling`
//! feature has no chunker to bind and keeps [`StubChunker`], which refuses
//! with the named code `chunker_not_wired` (HTTP 501).

/// What a chunk request asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkInput {
    /// The document text, already converted to Markdown.
    pub text: String,
    /// The most tokens one chunk may carry.
    pub token_limit: u32,
    /// Whether each chunk carries the heading it sits under.
    pub heading_context: bool,
}

/// One chunk of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Zero-based position in the document.
    pub index: usize,
    /// The chunk text.
    pub text: String,
    /// The nearest preceding heading, when `heading_context` was asked for.
    pub heading: Option<String>,
    /// The heading path from the top-level section down to `heading`.
    pub heading_path: Vec<String>,
}

/// Why a chunker refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkError {
    /// A stable code (`chunker_not_wired`, `token_limit_invalid`, ...).
    pub code: &'static str,
    /// Human-readable detail.
    pub message: String,
}

impl ChunkError {
    /// Build an error.
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// The chunking contract the serve route composes over.
pub trait Chunker: Send + Sync {
    /// Split one document into chunks.
    fn chunk(&self, input: &ChunkInput) -> Result<Vec<Chunk>, ChunkError>;

    /// Whether this is the production binding. The stub answers `false`, so
    /// `/capabilities` reports the route as not wired without guessing.
    fn is_wired(&self) -> bool {
        true
    }
}

/// The production binding: the library's heading-aware chunker (Orca item
/// 369) over the Markdown projection. The chunk input is Markdown text; it is
/// parsed into a typed document with [`crate::docling::export::from_markdown`]
/// and chunked with [`crate::docling::chunk::chunk`], so the HTTP route and
/// the MCP tool chunk exactly what the library chunks. `merge_peers` stays at
/// its library default (neighbouring chunks under one heading path join when
/// they fit), and the library's DocChunk meta maps onto the route's shape:
/// the heading path deepest-last becomes `heading_path`, its last entry (the
/// heading the chunk sits under) becomes `heading`.
#[cfg(feature = "docling")]
#[derive(Debug, Default, Clone, Copy)]
pub struct LibraryChunker;

#[cfg(feature = "docling")]
impl Chunker for LibraryChunker {
    fn chunk(&self, input: &ChunkInput) -> Result<Vec<Chunk>, ChunkError> {
        if input.token_limit == 0 {
            return Err(ChunkError::new(
                "token_limit_invalid",
                "the token limit must be at least 1",
            ));
        }
        let doc = crate::docling::export::from_markdown(&input.text);
        let chunks = crate::docling::chunk::chunk(
            &doc,
            &crate::docling::chunk::ChunkOptions {
                max_tokens: input.token_limit as usize,
                merge_peers: true,
            },
        );
        Ok(chunks
            .chunks
            .iter()
            .enumerate()
            .map(|(index, chunk)| Chunk {
                index,
                text: chunk.text.clone(),
                heading: if input.heading_context {
                    chunk.meta.headings.last().cloned()
                } else {
                    None
                },
                heading_path: if input.heading_context {
                    chunk.meta.headings.clone()
                } else {
                    Vec::new()
                },
            })
            .collect())
    }
}

/// The refusal stub: refuses, so a build without a bindable chunker answers
/// `501 chunker_not_wired` instead of pretending to chunk. It is the binding
/// of a build without the `docling` feature.
#[derive(Debug, Default, Clone, Copy)]
pub struct StubChunker;

impl Chunker for StubChunker {
    fn is_wired(&self) -> bool {
        false
    }

    fn chunk(&self, _input: &ChunkInput) -> Result<Vec<Chunk>, ChunkError> {
        Err(ChunkError::new(
            "chunker_not_wired",
            "this build has no chunker bound; see Orca item 369",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_refuses_with_the_named_code() {
        let error = StubChunker
            .chunk(&ChunkInput {
                text: "hello".into(),
                token_limit: 10,
                heading_context: true,
            })
            .expect_err("stub refuses");
        assert_eq!(error.code, "chunker_not_wired");
    }

    #[test]
    fn the_stub_reports_itself_unwired() {
        assert!(!StubChunker.is_wired());
    }

    #[cfg(feature = "docling")]
    #[test]
    fn the_library_binding_chunks_through_the_landed_chunker() {
        let chunks = LibraryChunker
            .chunk(&ChunkInput {
                text: "# Top\nalpha beta gamma\n\n# Second\ndelta epsilon\n".into(),
                token_limit: 10,
                heading_context: true,
            })
            .expect("chunk");
        // The library's meta maps onto the route's shape: the heading path
        // deepest-last becomes heading_path, its last entry the heading, and
        // content never straddles a section (a heading flushes the chunk).
        assert_eq!(chunks.len(), 2, "{chunks:?}");
        assert_eq!(chunks[0].index, 0);
        assert_eq!(chunks[0].heading.as_deref(), Some("Top"));
        assert_eq!(chunks[0].heading_path, vec!["Top".to_string()]);
        assert!(chunks[0].text.contains("alpha beta gamma"), "{chunks:?}");
        assert_eq!(chunks[1].index, 1);
        assert_eq!(chunks[1].heading.as_deref(), Some("Second"));
        assert_eq!(chunks[1].heading_path, vec!["Second".to_string()]);
        assert!(chunks[1].text.contains("delta epsilon"), "{chunks:?}");
        assert!(!chunks[1].text.contains("alpha"), "{chunks:?}");
    }

    #[cfg(feature = "docling")]
    #[test]
    fn the_library_binding_leaves_headings_out_when_not_asked() {
        let chunks = LibraryChunker
            .chunk(&ChunkInput {
                text: "# Top\nalpha beta gamma\n".into(),
                token_limit: 8,
                heading_context: false,
            })
            .expect("chunk");
        assert_eq!(chunks.len(), 1, "{chunks:?}");
        assert_eq!(chunks[0].heading, None);
        assert!(chunks[0].heading_path.is_empty());
        assert!(chunks[0].text.contains("alpha beta gamma"), "{chunks:?}");
    }

    #[cfg(feature = "docling")]
    #[test]
    fn the_library_binding_refuses_a_zero_limit() {
        let error = LibraryChunker
            .chunk(&ChunkInput {
                text: "x".into(),
                token_limit: 0,
                heading_context: false,
            })
            .expect_err("zero limit");
        assert_eq!(error.code, "token_limit_invalid");
    }

    #[cfg(feature = "docling")]
    #[test]
    fn the_library_binding_reports_itself_wired() {
        assert!(LibraryChunker.is_wired());
    }
}
