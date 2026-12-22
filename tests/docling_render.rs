//! The model-free renders and the chunker, over the typed document: each
//! render round-trips through the matching reader, or its loss is named in
//! `docs/FORMATS.md`, and the chunker is heading-aware and token-limited.

#![cfg(feature = "docling")]

use serde_json::json;

use superdocuments::docling::chunk::{
    chunk, count_tokens, text_content, ChunkOptions, TOKENIZER_NAME,
};
use superdocuments::docling::render::{html_escape, NoPageImages, PageImage, PageImageSource};
use superdocuments::docling::{from_markdown, from_vtt, DoclingDocument};

fn sample_markdown() -> &'static str {
    "\
# Introduction

A first paragraph with a list and a table below it.

## A list

- one
- two
  - nested

1. first
2. second

## A table

| name | value |
| --- | --- |
| alpha | 1 |
| beta | 2 |

```rust
fn main() {}
```

A closing paragraph.
"
}

fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn text_render_keeps_reading_order_and_structure() {
    let document = from_markdown(sample_markdown());
    let text = document.export_to_text();
    let intro = text.find("Introduction").expect("heading");
    let list = text.find("- one").expect("bullet");
    let nested = text.find("  - nested").expect("nested bullet");
    let ordered = text.find("1. first").expect("ordered marker");
    let table = text.find("alpha | 1").expect("table row");
    let code = text.find("fn main() {}").expect("code");
    let closing = text.find("A closing paragraph.").expect("closing");
    assert!(intro < list);
    assert!(list < nested);
    assert!(nested < ordered);
    assert!(ordered < table);
    assert!(table < code);
    assert!(code < closing);
    assert!(text.ends_with("A closing paragraph.\n"));
}

#[test]
fn webvtt_round_trips_through_the_reader() {
    let source = b"WEBVTT

NOTE a comment

1
00:00:01.000 --> 00:00:04.000
Hello there.

00:01.500 --> 00:02.000
Second cue
with two lines
";
    let transcript = superdocuments::webvtt::parse(source).expect("parse");
    let document = from_vtt(&transcript);
    let rendered = document.export_to_vtt();
    assert!(rendered.starts_with("WEBVTT\n\n"));
    let again = superdocuments::webvtt::parse(rendered.as_bytes()).expect("re-parse");
    assert_eq!(again.cues.len(), transcript.cues.len());
    for (before, after) in transcript.cues.iter().zip(again.cues.iter()) {
        assert_eq!(before.id, after.id);
        assert_eq!(
            superdocuments::docling::parse_vtt_timestamp(&before.start),
            superdocuments::docling::parse_vtt_timestamp(&after.start)
        );
        assert_eq!(
            superdocuments::docling::parse_vtt_timestamp(&before.end),
            superdocuments::docling::parse_vtt_timestamp(&after.end)
        );
        assert_eq!(before.text, after.text);
    }
}

#[test]
fn webvtt_cue_settings_round_trip() {
    let source = b"WEBVTT\n\n00:00:01.000 --> 00:00:04.000 position:10% line:2 align:start size:80%\nFour settings.\n\n00:00:05.000 --> 00:00:06.500 vertical:rl region:fred align:end\nThe other two.\n";
    let transcript = superdocuments::webvtt::parse(source).expect("parse");
    assert!(transcript.cues.iter().all(|cue| !cue.settings.is_empty()));
    let document = from_vtt(&transcript);
    let rendered = document.export_to_vtt();
    let again = superdocuments::webvtt::parse(rendered.as_bytes()).expect("re-parse");
    assert_eq!(again.cues.len(), transcript.cues.len());
    for (before, after) in transcript.cues.iter().zip(again.cues.iter()) {
        assert_eq!(before.settings, after.settings);
        assert_eq!(before.text, after.text);
    }
    let settings = superdocuments::docling::VttCueSettings::parse(&transcript.cues[0].settings);
    assert_eq!(settings.position(), Some("10%"));
    assert_eq!(settings.line(), Some("2"));
    assert_eq!(settings.align(), Some("start"));
    assert_eq!(settings.size(), Some("80%"));
}

#[test]
fn webvtt_without_settings_renders_exactly_as_before() {
    let source = b"WEBVTT\n\n1\n00:00:01.000 --> 00:00:04.000\nHello there.\n\n00:01.500 --> 00:02.000\nSecond cue\nwith two lines\n";
    let transcript = superdocuments::webvtt::parse(source).expect("parse");
    let document = from_vtt(&transcript);
    assert_eq!(
        document.export_to_vtt(),
        "WEBVTT\n\n1\n00:00:01.000 --> 00:00:04.000\nHello there.\n\n00:00:01.500 --> 00:00:02.000\nSecond cue\nwith two lines\n\n"
    );
}

#[test]
fn webvtt_of_a_document_without_times_has_no_cues() {
    let document = from_markdown("# A title\n\nSome prose.\n");
    let rendered = document.export_to_vtt();
    assert_eq!(rendered, "WEBVTT\n\n");
    let transcript = superdocuments::webvtt::parse(rendered.as_bytes()).expect("parse");
    assert!(transcript.cues.is_empty());
}

fn latex_text(document: &superdocuments::latex::Document) -> String {
    use superdocuments::latex::{Block, Inline};

    fn inlines(out: &mut Vec<String>, value: &[Inline]) {
        let text = superdocuments::latex::plain_text(value);
        if !text.trim().is_empty() {
            out.push(text);
        }
    }

    fn blocks(out: &mut Vec<String>, value: &[Block]) {
        for block in value {
            match block {
                Block::Section(section) => inlines(out, &section.title),
                Block::Paragraph(paragraph) => inlines(out, paragraph),
                Block::List(list) => {
                    for item in &list.items {
                        blocks(out, &item.blocks);
                    }
                }
                Block::Table(table) => {
                    for row in &table.rows {
                        let cells: Vec<String> = row
                            .cells
                            .iter()
                            .map(|cell| superdocuments::latex::plain_text(&cell.content))
                            .collect();
                        out.push(cells.join(" | "));
                    }
                }
                Block::Math(math) => {
                    for row in &math.rows {
                        out.push(row.tex.clone());
                    }
                }
                Block::Verbatim(verbatim) => out.push(verbatim.text.clone()),
                Block::Figure(figure) => {
                    if let Some(caption) = &figure.caption {
                        inlines(out, caption);
                    }
                }
                Block::Theorem(theorem) => blocks(out, &theorem.body),
                Block::Quote(quote) => blocks(out, quote),
            }
        }
    }

    let mut parts = Vec::new();
    if let Some(title) = &document.title {
        inlines(&mut parts, title);
    }
    blocks(&mut parts, &document.blocks);
    parts.join(" ")
}

#[test]
fn latex_round_trips_through_the_latex_parser() {
    let source = r"\section{Introduction}
Some text with 50\% and a \& sign.

\subsection{Lists}
\begin{itemize}
\item first item
\item second item
\end{itemize}

\begin{tabular}{ll}
\hline
alpha & 1 \\
beta & 2 \\
\hline
\end{tabular}

\begin{equation}
E = mc^2
\end{equation}

\begin{verbatim}
verbatim line
\end{verbatim}
";
    let markdown =
        superdocuments::document::convert_bytes("tex", source.as_bytes()).expect("latex reader");
    let document = from_markdown(&markdown);
    let rendered = document.export_to_latex();
    let parsed = superdocuments::latex::parse(&rendered);
    let expected = normalize(&text_content(&document));
    let actual = normalize(&latex_text(&parsed));
    assert_eq!(actual, expected, "LaTeX did not round-trip:\n{rendered}");
}

#[test]
fn html_split_page_puts_each_page_image_beside_its_html() {
    let document = from_markdown("# One\n\nFirst page text.\n\n# Two\n\nSecond page text.");
    // Give the two headings page provenance by round-tripping the JSON value.
    let mut value = document.export_to_dict();
    value["texts"][0]["prov"] = json!([{"page_no": 1, "bbox": {"l": 0.0, "t": 0.0, "r": 10.0, "b": 10.0, "coord_origin": "TOPLEFT"}, "charspan": [0, 3]}]);
    value["texts"][1]["prov"] = json!([{"page_no": 1, "bbox": {"l": 0.0, "t": 20.0, "r": 10.0, "b": 30.0, "coord_origin": "TOPLEFT"}, "charspan": [0, 16]}]);
    value["texts"][2]["prov"] = json!([{"page_no": 2, "bbox": {"l": 0.0, "t": 0.0, "r": 10.0, "b": 10.0, "coord_origin": "TOPLEFT"}, "charspan": [0, 3]}]);
    value["texts"][3]["prov"] = json!([{"page_no": 2, "bbox": {"l": 0.0, "t": 20.0, "r": 10.0, "b": 30.0, "coord_origin": "TOPLEFT"}, "charspan": [0, 17]}]);
    let document: DoclingDocument = serde_json::from_value(value).expect("re-read");

    struct FakeImages;
    impl PageImageSource for FakeImages {
        fn page_image(&self, page_no: i64) -> Option<PageImage> {
            (page_no == 1).then(|| PageImage {
                mime_type: "image/png".to_string(),
                bytes: b"fakepng".to_vec(),
            })
        }
    }

    let pages = document.export_to_html_split_page_with(&FakeImages);
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].page_no, Some(1));
    assert_eq!(pages[1].page_no, Some(2));
    assert!(pages[0].html.contains("<h1>One</h1>"));
    assert!(pages[0].html.contains("First page text."));
    assert!(!pages[0].html.contains("Second page text."));
    assert!(pages[0].html.contains("data:image/png;base64,ZmFrZXBuZw=="));
    assert!(pages[1].html.contains("<h1>Two</h1>"));
    assert!(pages[1].html.contains("page image not available"));

    let plain = document.export_to_html_split_page();
    assert!(plain[0].html.contains("page image not available"));
}

#[test]
fn html_of_an_unpaged_document_is_one_page() {
    let document = from_markdown("# Title\n\nBody.");
    let pages = document.export_to_html_split_page();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].page_no, None);
    assert!(pages[0].html.contains("<h1>Title</h1>"));
    assert!(pages[0].html.contains("<p class=\"text\">Body.</p>"));
}

#[test]
fn yaml_of_a_document_names_every_item() {
    let document = from_markdown("# Title\n\nBody.\n");
    let yaml = document.export_to_yaml();
    assert!(yaml.contains("schema_name: DoclingDocument\n"));
    assert!(yaml.contains("name: document\n"));
    assert!(yaml.contains("label: section_header\n"));
    assert!(yaml.contains("text: Body.\n"));
    assert!(yaml.ends_with('\n'));
}

fn long_markdown() -> String {
    let mut text = String::new();
    for section in 1..=4 {
        text.push_str(&format!("# Section {section}\n\n"));
        for paragraph in 1..=3 {
            text.push_str(&format!(
                "Paragraph {paragraph} of section {section}: {}\n\n",
                "the quick brown fox jumps over the lazy dog. ".repeat(6)
            ));
        }
        text.push_str(&format!("## Subsection {section}.1\n\n"));
        text.push_str(&format!(
            "A long subsection paragraph: {}\n\n",
            "token limited chunking keeps headings with their text. ".repeat(10)
        ));
    }
    text
}

#[test]
fn every_chunk_is_within_its_token_limit() {
    let document = from_markdown(&long_markdown());
    for max_tokens in [8usize, 16, 64, 128, 512] {
        let chunks = chunk(
            &document,
            &ChunkOptions {
                max_tokens,
                merge_peers: true,
            },
        );
        assert!(!chunks.chunks.is_empty(), "no chunks at {max_tokens}");
        assert_eq!(chunks.tokenizer.name, TOKENIZER_NAME);
        assert!(chunks.tokenizer.approximation);
        for (index, chunk) in chunks.chunks.iter().enumerate() {
            let mut context = chunk.text.clone();
            if !chunk.meta.headings.is_empty() {
                context = format!("{}\n{}", chunk.meta.headings.join("\n"), chunk.text);
            }
            assert!(
                count_tokens(&context) <= max_tokens,
                "chunk {index} at {max_tokens} tokens: {} > {}",
                count_tokens(&context),
                max_tokens
            );
            assert_eq!(chunk.meta.token_count, count_tokens(&context));
        }
    }
}

#[test]
fn a_chunk_never_splits_a_heading_from_its_first_paragraph() {
    let document = from_markdown(&long_markdown());
    let chunks = chunk(
        &document,
        &ChunkOptions {
            max_tokens: 40,
            merge_peers: false,
        },
    );
    let headings: Vec<String> = document
        .texts
        .iter()
        .flatten()
        .filter(|item| item["label"] == "section_header")
        .map(|item| item["text"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(!headings.is_empty());
    for heading in headings {
        let first = chunks
            .chunks
            .iter()
            .find(|chunk| chunk.meta.headings.contains(&heading))
            .unwrap_or_else(|| panic!("heading {heading:?} has no chunk"));
        // The heading's own line is the chunk's first text, and the chunk carries
        // content after it: the heading is never alone.
        assert!(
            first.text.starts_with(&heading),
            "chunk for {heading:?} does not start with it: {:?}",
            first.text
        );
        let rest = first.text[heading.len()..].trim();
        assert!(
            !rest.is_empty(),
            "heading {heading:?} was split from its first paragraph"
        );
    }
}

#[test]
fn concatenating_chunks_reproduces_the_text_content() {
    let document = from_markdown(&long_markdown());
    for max_tokens in [16usize, 64, 512] {
        let chunks = chunk(
            &document,
            &ChunkOptions {
                max_tokens,
                merge_peers: true,
            },
        );
        let joined = chunks
            .chunks
            .iter()
            .map(|chunk| chunk.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        assert_eq!(
            normalize(&joined),
            normalize(&text_content(&document)),
            "chunks lost text at {max_tokens}"
        );
    }
}

#[test]
fn chunk_json_names_the_counter() {
    let document = from_markdown("# H\n\nSome text.\n");
    let chunks = chunk(&document, &ChunkOptions::default());
    let value: serde_json::Value = serde_json::from_str(&chunks.to_json()).expect("valid JSON");
    assert_eq!(value["tokenizer"]["name"], json!(TOKENIZER_NAME));
    assert_eq!(value["tokenizer"]["approximation"], json!(true));
    assert_eq!(value["max_tokens"], json!(512));
    let first = &value["chunks"][0];
    assert!(first["text"].is_string());
    assert!(first["meta"]["token_count"].as_u64().unwrap() > 0);
    assert_eq!(
        first["meta"]["schema_name"],
        json!("docling_core.transforms.chunker.DocMeta")
    );
}

#[test]
fn no_page_images_is_the_default_source() {
    assert!(NoPageImages.page_image(1).is_none());
    assert_eq!(html_escape("<x>"), "&lt;x&gt;");
}
