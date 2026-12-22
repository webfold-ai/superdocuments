//! The chunking composition point.
//!
//! `POST /v1/chunk/{token_limit}` is defined over [`Chunker`], not over a
//! concrete chunker. The library's chunker lands with Orca item 369; until it
//! merges this crate binds [`StubChunker`], which refuses with the named code
//! `chunker_not_wired` (HTTP 501). When 369 is on main the binding becomes one
//! line in [`crate::serve::state::Engine::new`], and the route's contract is
//! already covered by [`WordChunker`] in the tests.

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

/// The production binding until the library chunker merges: refuses, so the
/// route answers `501 chunker_not_wired` instead of pretending to chunk.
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

/// A reference chunker: heading-aware, whitespace-token-limited. It exists so
/// the route's contract (limits, heading context, ordering, errors) is fully
/// tested before the library chunker is bound; it is not the production
/// binding.
#[derive(Debug, Default, Clone, Copy)]
pub struct WordChunker;

impl Chunker for WordChunker {
    fn chunk(&self, input: &ChunkInput) -> Result<Vec<Chunk>, ChunkError> {
        if input.token_limit == 0 {
            return Err(ChunkError::new(
                "token_limit_invalid",
                "the token limit must be at least 1",
            ));
        }
        let limit = input.token_limit as usize;
        let mut chunks = Vec::new();
        let mut path: Vec<String> = Vec::new();
        // One section is a heading plus the lines under it.
        let mut section = String::new();
        let mut section_heading: Option<String> = None;
        let mut section_path: Vec<String> = Vec::new();

        let flush = |section: &str,
                     heading: &Option<String>,
                     heading_path: &[String],
                     chunks: &mut Vec<Chunk>| {
            let words: Vec<&str> = section.split_whitespace().collect();
            for group in words.chunks(limit) {
                if group.is_empty() {
                    continue;
                }
                chunks.push(Chunk {
                    index: chunks.len(),
                    text: group.join(" "),
                    heading: input.heading_context.then(|| heading.clone()).flatten(),
                    heading_path: if input.heading_context {
                        heading_path.to_vec()
                    } else {
                        Vec::new()
                    },
                });
            }
        };

        for line in input.text.lines() {
            if let Some((level, title)) = markdown_heading(line) {
                flush(&section, &section_heading, &section_path, &mut chunks);
                section.clear();
                path.truncate(level.saturating_sub(1));
                path.push(title.to_string());
                section_heading = Some(title.to_string());
                section_path = path.clone();
            } else {
                section.push_str(line);
                section.push('\n');
            }
        }
        flush(&section, &section_heading, &section_path, &mut chunks);
        Ok(chunks)
    }
}

fn markdown_heading(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed[hashes..].strip_prefix(' ')?;
    Some((hashes, rest.trim_end_matches('#').trim()))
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
    fn the_reference_chunker_respects_the_limit_and_carries_headings() {
        let text = "# Top\nalpha beta gamma\n# Second\ndelta epsilon\n";
        let chunks = WordChunker
            .chunk(&ChunkInput {
                text: text.into(),
                token_limit: 2,
                heading_context: true,
            })
            .expect("chunk");
        assert_eq!(
            chunks
                .iter()
                .map(|c| (c.index, c.text.as_str(), c.heading.as_deref()))
                .collect::<Vec<_>>(),
            vec![
                (0, "alpha beta", Some("Top")),
                (1, "gamma", Some("Top")),
                (2, "delta epsilon", Some("Second")),
            ]
        );
        assert_eq!(chunks[0].heading_path, vec!["Top".to_string()]);
        assert_eq!(chunks[2].heading_path, vec!["Second".to_string()]);
    }

    #[test]
    fn headings_can_be_left_out() {
        let chunks = WordChunker
            .chunk(&ChunkInput {
                text: "# Top\nalpha\n".into(),
                token_limit: 5,
                heading_context: false,
            })
            .expect("chunk");
        assert_eq!(chunks[0].heading, None);
        assert!(chunks[0].heading_path.is_empty());
    }

    #[test]
    fn a_zero_limit_is_refused() {
        let error = WordChunker
            .chunk(&ChunkInput {
                text: "x".into(),
                token_limit: 0,
                heading_context: false,
            })
            .expect_err("zero limit");
        assert_eq!(error.code, "token_limit_invalid");
    }
}
