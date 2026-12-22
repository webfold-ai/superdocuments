//! The RAG surface: heading-aware, token-limited chunks of the typed document.
//!
//! The shape follows docling's `HybridChunker` (`docling_core.transforms.chunker`):
//! a chunk is `{"text": ..., "meta": ...}`, the meta carries the heading path and
//! the document items it came from, and the text is token-limited. Docling counts
//! tokens with a pretrained model tokenizer. This crate has none, so the counter is
//! the documented approximation [`count_tokens`], named in the JSON output so a
//! consumer never guesses.
//!
//! Rules:
//! * A heading is context, never content: it is not emitted as a chunk of its own
//!   (docling's `always_emit_headings` is off by default).
//! * The heading context is the current heading path, keeping the deepest headings
//!   that fit in half the token budget; a heading longer than that is truncated at a
//!   word boundary. A chunk therefore always has room for content.
//! * Content is split only at a token limit, preferring whitespace boundaries, and
//!   never before the first content item of a heading: a heading always travels with
//!   the start of its first paragraph.
//! * `merge_peers` (default on, like docling) joins neighbouring chunks with the same
//!   heading path when the joined chunk still fits.

use serde::Serialize;
use serde_json::Value;

use crate::docling::render::{page_numbers, rich_text, table_grid, walk, Visitor};
use crate::docling::types::{DoclingDocument, TableItem};

/// The name of the token counter, written in every chunk JSON.
pub const TOKENIZER_NAME: &str = "charclass-approx-v1";
/// The schema name docling's chunk meta carries.
pub const CHUNK_SCHEMA_NAME: &str = "docling_core.transforms.chunker.DocMeta";
/// The chunk schema version this shape follows.
pub const CHUNK_SCHEMA_VERSION: &str = "1.0.0";
/// The default chunk limit, in tokens.
pub const DEFAULT_MAX_TOKENS: usize = 512;

/// The documented token approximation: a GPT-style character-class rule.
///
/// * a run of letters, digits or `_` costs `ceil(chars / 4)` tokens (about four
///   characters per token);
/// * a CJK character (Han, Hiragana, Katakana, Hangul) costs one token each;
/// * any other non-whitespace character (punctuation, symbols) costs one token;
/// * whitespace costs nothing.
///
/// It is an approximation, labelled as one: the build has no pretrained subword
/// tokenizer (the house `tokenizer` crate learns its vocabulary from text and has
/// no pretrained one), so there is no real subword count to compare against. Its
/// deviation from a whitespace word count and from `chars / 4` is measured on the
/// bench fixtures by `benches/conversion` and recorded with the bench rows.
pub fn count_tokens(text: &str) -> usize {
    let mut tokens = 0usize;
    let mut run = 0usize;
    let flush = |run: &mut usize, tokens: &mut usize| {
        if *run > 0 {
            *tokens += run.div_ceil(4);
            *run = 0;
        }
    };
    for c in text.chars() {
        if c.is_whitespace() {
            flush(&mut run, &mut tokens);
        } else if is_cjk(c) {
            flush(&mut run, &mut tokens);
            tokens += 1;
        } else if c.is_alphanumeric() || c == '_' {
            run += 1;
        } else {
            flush(&mut run, &mut tokens);
            tokens += 1;
        }
    }
    flush(&mut run, &mut tokens);
    tokens
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF     // Hiragana, Katakana
        | 0x3400..=0x4DBF   // CJK extension A
        | 0x4E00..=0x9FFF   // CJK unified ideographs
        | 0xF900..=0xFAFF   // CJK compatibility ideographs
        | 0xAC00..=0xD7AF   // Hangul syllables
        | 0x20000..=0x2FA1F // CJK extensions B-F
    )
}

/// Chunking options.
#[derive(Debug, Clone)]
pub struct ChunkOptions {
    /// The maximum tokens per chunk (context and text together). At least 2.
    pub max_tokens: usize,
    /// Join neighbouring chunks that share a heading path when they fit.
    pub merge_peers: bool,
}

impl Default for ChunkOptions {
    fn default() -> Self {
        ChunkOptions {
            max_tokens: DEFAULT_MAX_TOKENS,
            merge_peers: true,
        }
    }
}

/// The token counter's identity, in the JSON output.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TokenizerInfo {
    pub name: &'static str,
    pub approximation: bool,
    pub description: &'static str,
}

/// One chunk.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Chunk {
    pub text: String,
    pub meta: ChunkMeta,
}

/// A chunk's metadata, following docling's `DocMeta` keys and adding the count.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChunkMeta {
    pub schema_name: &'static str,
    pub version: &'static str,
    /// The heading path in force when the chunk starts, deepest-last.
    pub headings: Vec<String>,
    /// The `self_ref` of every document item in the chunk, in order.
    pub doc_items: Vec<String>,
    /// The page numbers the chunk's items name.
    pub page_numbers: Vec<i64>,
    /// Tokens in `headings` plus `text`, by [`count_tokens`].
    pub token_count: usize,
}

/// The chunks of one document, with the counter that produced them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Chunks {
    pub name: &'static str,
    pub version: &'static str,
    pub max_tokens: usize,
    pub tokenizer: TokenizerInfo,
    pub chunks: Vec<Chunk>,
}

impl Chunks {
    /// The JSON output (one object with the counter and the chunk list).
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Pretty JSON.
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// Chunk a document.
pub fn chunk(doc: &DoclingDocument, options: &ChunkOptions) -> Chunks {
    let mut chunker = Chunker {
        doc,
        max_tokens: options.max_tokens.max(2),
        headings: Vec::new(),
        chunks: Vec::new(),
        text: String::new(),
        chunk_headings: Vec::new(),
        doc_items: Vec::new(),
        pages: Vec::new(),
        content_items: 0,
    };
    walk(doc, &mut chunker);
    chunker.flush();
    let chunks = if options.merge_peers {
        merge_peers(chunker.chunks, chunker.max_tokens)
    } else {
        chunker.chunks
    };
    Chunks {
        name: "superdocuments-hybrid-chunker",
        version: "1.0.0",
        max_tokens: chunker.max_tokens,
        tokenizer: TokenizerInfo {
            name: TOKENIZER_NAME,
            approximation: true,
            description: "character-class approximation: ceil(chars/4) per alphanumeric run, 1 per CJK character, 1 per punctuation character, 0 per whitespace",
        },
        chunks,
    }
}

/// The document's text content in reading order, the same text the chunker emits:
/// one item per block, table rows as `cell | cell`. Concatenating the chunks (with
/// whitespace normalised) reproduces this.
pub fn text_content(doc: &DoclingDocument) -> String {
    let mut content = TextContent {
        doc,
        parts: Vec::new(),
    };
    walk(doc, &mut content);
    content.parts.join("\n\n")
}

struct TextContent<'a> {
    doc: &'a DoclingDocument,
    parts: Vec<String>,
}

impl Visitor for TextContent<'_> {
    fn text(&mut self, item: &Value, _depth: usize) {
        let text = rich_text(self.doc, item);
        let text = text.trim();
        if !text.is_empty() {
            self.parts.push(text.to_string());
        }
    }

    fn table(&mut self, item: &TableItem) {
        let text = table_text(item);
        if !text.is_empty() {
            self.parts.push(text);
        }
    }
}

fn table_text(item: &TableItem) -> String {
    table_grid(item)
        .iter()
        .map(|row| row.join(" | ").trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn contextualized(headings: &[String], text: &str) -> String {
    if headings.is_empty() {
        text.to_string()
    } else {
        format!("{}\n{}", headings.join("\n"), text)
    }
}

struct Chunker<'a> {
    doc: &'a DoclingDocument,
    max_tokens: usize,
    headings: Vec<(u32, String)>,
    chunks: Vec<Chunk>,
    text: String,
    chunk_headings: Vec<String>,
    doc_items: Vec<String>,
    pages: Vec<i64>,
    /// Non-heading items in the current chunk.
    content_items: usize,
}

impl Chunker<'_> {
    fn count(&self, headings: &[String], text: &str) -> usize {
        count_tokens(&contextualized(headings, text))
    }

    /// The heading context of the next chunk: the deepest headings that fit in half
    /// the budget, so content always has room. A single heading over the cap is
    /// truncated at a word boundary.
    fn heading_context(&self) -> Vec<String> {
        let budget = self.max_tokens / 2;
        let mut kept: Vec<String> = Vec::new();
        for (_, text) in self.headings.iter().rev() {
            let mut candidate = vec![text.clone()];
            candidate.extend(kept.iter().cloned());
            if count_tokens(&candidate.join("\n")) <= budget {
                kept = candidate;
            } else {
                break;
            }
        }
        if kept.is_empty() {
            if let Some((_, text)) = self.headings.last() {
                kept.push(truncate_tokens(text, budget));
            }
        }
        kept
    }

    fn push_meta(&mut self, reference: &str, pages: &[i64]) {
        if !self.doc_items.iter().any(|r| r == reference) {
            self.doc_items.push(reference.to_string());
        }
        for page in pages {
            if !self.pages.contains(page) {
                self.pages.push(*page);
            }
        }
    }

    fn flush(&mut self) {
        let text = self.text.trim_end().to_string();
        if text.trim().is_empty() {
            self.text.clear();
            self.doc_items.clear();
            self.pages.clear();
            return;
        }
        let token_count = self.count(&self.chunk_headings, &text);
        self.chunks.push(Chunk {
            text,
            meta: ChunkMeta {
                schema_name: CHUNK_SCHEMA_NAME,
                version: CHUNK_SCHEMA_VERSION,
                headings: std::mem::take(&mut self.chunk_headings),
                doc_items: std::mem::take(&mut self.doc_items),
                page_numbers: std::mem::take(&mut self.pages),
                token_count,
            },
        });
        self.text.clear();
        self.content_items = 0;
    }

    /// Whether `self.text` plus `extra` fits with `headings`.
    fn fits(&self, headings: &[String], extra: &str) -> bool {
        let candidate = if self.text.is_empty() {
            extra.to_string()
        } else {
            format!("{}\n\n{}", self.text, extra)
        };
        self.count(headings, &candidate) <= self.max_tokens
    }

    /// The longest prefix of `text` that fits with `headings` and the chunk text
    /// already accumulated, preferring a whitespace boundary; at least one character.
    fn split_point(&self, headings: &[String], text: &str) -> usize {
        let mut boundaries: Vec<usize> = vec![0];
        for (index, c) in text.char_indices() {
            if c.is_whitespace() {
                boundaries.push(index);
            }
        }
        boundaries.push(text.len());
        boundaries.dedup();
        // Binary search the largest boundary whose prefix fits.
        let (mut low, mut high) = (0usize, boundaries.len() - 1);
        while low < high {
            let mid = (low + high).div_ceil(2);
            if self.fits(headings, &text[..boundaries[mid]]) {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        let mut best = boundaries[low];
        if best == 0 {
            // Not even a whitespace boundary fits: take characters while they do.
            for (index, _) in text.char_indices().skip(1) {
                if self.fits(headings, &text[..index]) {
                    best = index;
                } else {
                    break;
                }
            }
        }
        if best == 0 {
            best = text.chars().next().map(char::len_utf8).unwrap_or(0);
        }
        // Never split a word when a word boundary fits: back off to the last
        // whitespace (a word longer than the whole limit is still split).
        if best < text.len() && !text[best..].chars().next().is_some_and(char::is_whitespace) {
            if let Some(space) = text[..best].rfind(char::is_whitespace) {
                if space > 0 {
                    best = space;
                }
            }
        }
        best
    }

    fn add_item(&mut self, reference: &str, text: &str, pages: &[i64], is_heading: bool) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let headings = self.heading_context();
        let mut remaining = text.to_string();
        loop {
            if remaining.is_empty() {
                break;
            }
            if self.text.is_empty() {
                self.chunk_headings = headings.clone();
            }
            let candidate = if self.text.is_empty() {
                remaining.clone()
            } else {
                format!("{}\n\n{}", self.text, remaining)
            };
            if self.count(&self.chunk_headings, &candidate) <= self.max_tokens {
                self.text = candidate;
                self.push_meta(reference, pages);
                if !is_heading {
                    self.content_items += 1;
                }
                break;
            }
            let split = self.split_point(&self.chunk_headings, &remaining);
            // A word that does not fit in the room left ends the chunk instead of
            // being cut in two; only a chunk with nothing but its heading, or a
            // word longer than the whole limit, is split mid-word.
            if split > 0
                && split < remaining.len()
                && !remaining[split..]
                    .chars()
                    .next()
                    .is_some_and(char::is_whitespace)
                && self.content_items > 0
            {
                self.flush();
                continue;
            }
            if split == 0 {
                // No room at all: drop what is there and retry with a fresh chunk.
                if !self.text.is_empty() {
                    self.flush();
                    continue;
                }
                // Force one character so the loop always makes progress.
                let forced = remaining.chars().next().map(char::len_utf8).unwrap_or(0);
                if forced == 0 {
                    break;
                }
                self.text.push_str(&remaining[..forced]);
                self.push_meta(reference, pages);
                self.flush();
                remaining = remaining[forced..].trim_start().to_string();
                continue;
            }
            let head = remaining[..split].trim_end().to_string();
            let tail = remaining[split..].trim_start().to_string();
            if !head.is_empty() {
                if !self.text.is_empty() {
                    self.text.push_str("\n\n");
                }
                self.text.push_str(&head);
                self.push_meta(reference, pages);
                if !is_heading {
                    self.content_items += 1;
                }
            }
            self.flush();
            remaining = tail;
        }
    }
}

impl Visitor for Chunker<'_> {
    fn text(&mut self, item: &Value, _depth: usize) {
        let label = item
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("text")
            .to_string();
        let text = rich_text(self.doc, item);
        if label == "section_header" {
            // A new heading starts a new chunk: context never straddles sections.
            self.flush();
            let level = item.get("level").and_then(Value::as_u64).unwrap_or(1) as u32;
            self.headings.retain(|(l, _)| *l < level);
            self.headings.push((level, text.trim().to_string()));
            // The heading is content (docling's hierarchical chunker emits it as an
            // item) and it opens the chunk its first paragraph continues, so it is
            // never flushed on its own.
            let heading = text.trim().to_string();
            let reference = item
                .get("self_ref")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let pages = page_numbers(item);
            self.add_item(&reference, &heading, &pages, true);
            return;
        }
        let reference = item
            .get("self_ref")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let pages = page_numbers(item);
        self.add_item(&reference, &text, &pages, false);
    }

    fn table(&mut self, item: &TableItem) {
        let mut pages = Vec::new();
        for prov in item.prov.iter().flatten() {
            if !pages.contains(&prov.page_no) {
                pages.push(prov.page_no);
            }
        }
        self.add_item(&item.self_ref, &table_text(item), &pages, false);
    }
}

fn truncate_tokens(text: &str, budget: usize) -> String {
    let mut end = 0;
    let mut last_word = 0;
    for (index, c) in text.char_indices() {
        if count_tokens(&text[..index + c.len_utf8()]) > budget {
            break;
        }
        end = index + c.len_utf8();
        if c.is_whitespace() {
            last_word = index;
        }
    }
    if last_word > 0 && last_word < end {
        end = last_word;
    }
    text[..end].trim_end().to_string()
}

fn merge_peers(chunks: Vec<Chunk>, max_tokens: usize) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    for chunk in chunks {
        if let Some(last) = out.last_mut() {
            if last.meta.headings == chunk.meta.headings {
                let merged = format!("{}\n\n{}", last.text, chunk.text);
                if count_tokens(&contextualized(&last.meta.headings, &merged)) <= max_tokens {
                    last.text = merged;
                    last.meta.token_count =
                        count_tokens(&contextualized(&last.meta.headings, &last.text));
                    for item in chunk.meta.doc_items {
                        if !last.meta.doc_items.contains(&item) {
                            last.meta.doc_items.push(item);
                        }
                    }
                    for page in chunk.meta.page_numbers {
                        if !last.meta.page_numbers.contains(&page) {
                            last.meta.page_numbers.push(page);
                        }
                    }
                    continue;
                }
            }
        }
        out.push(chunk);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_approximation_shapes() {
        assert_eq!(count_tokens(""), 0);
        assert_eq!(count_tokens("   \n\t"), 0);
        assert_eq!(count_tokens("abcd"), 1);
        assert_eq!(count_tokens("abcde"), 2);
        assert_eq!(count_tokens("hello, world"), 5); // 2 + 1 + 2
        assert_eq!(count_tokens("中文"), 2);
        assert_eq!(count_tokens("--"), 2);
    }

    #[test]
    fn truncate_respects_the_budget() {
        let text = "one two three four five six seven eight";
        let truncated = truncate_tokens(text, 4);
        assert!(count_tokens(&truncated) <= 4);
        assert!(text.starts_with(&truncated));
    }
}
