<div align="center">

# superdocuments

![superdocuments](assets/social-card.png)

**A Rust library that converts DOCX, PPTX, XLSX, EPUB, RTF, HTML, PDF text and other documents to Markdown or typed Rust data.**

[![CI](https://github.com/webfold-ai/superdocuments/actions/workflows/ci.yml/badge.svg)](https://github.com/webfold-ai/superdocuments/actions/workflows/ci.yml)
[![Licence: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![MSRV 1.89](https://img.shields.io/badge/Rust-1.89+-dea584.svg)](Cargo.toml)

[Formats](docs/FORMATS.md) · [Architecture](docs/ARCHITECTURE.md) · [Benchmarks](#benchmarks) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

</div>

`superdocuments` reads DOCX, DOCM, PPTX, XLSX, XLSM, XLS, XLSB, ODT, ODP, ODS, EPUB, RTF, CSV, HTML, LaTeX, BibTeX, arXiv e-prints, WebVTT, iCalendar and MIME email, and turns them into Markdown or structured Rust types — in process, with no GPU, no model downloads and no Python. PDF text extraction is native (with an optional OCR fallback that hands a scanned page's own embedded image to `tesseract`); legacy binary `.xls` is read through the in-repo `sheetfold/` fork. It is the conversion engine behind [`webfold`](https://github.com/webfold-ai/webfold), which re-exports it.

> **Status: research build (0.9.1).** Not production-ready. Interfaces, formats and results may change without notice while the crate is hardened toward a production release. Known gaps are listed [below](#known-gaps).

## Quick start

```toml
[dependencies]
superdocuments = { git = "https://github.com/webfold-ai/superdocuments", tag = "v0.9.1" }
```

```rust
// Any supported format, routed by extension:
let markdown = superdocuments::document::convert_bytes("docx", bytes)?;
// Or from a path:
let markdown = superdocuments::document::convert_path(std::path::Path::new("slides.pptx"))?;
// Structured access instead of Markdown:
let sheets = superdocuments::xlsx::read_workbook(bytes)?; // Vec<Worksheet { index, name, rows }>
let book = superdocuments::epub::read(bytes)?;            // Book { manifest, spine, title }
```

Run the converter locally without writing code:

```sh
git clone https://github.com/webfold-ai/superdocuments
cd superdocuments
cargo run --example sd_convert -- tests/fixtures/office/basic.docx
```

## DoclingDocument export

A superdocuments document validates as a DoclingDocument 1.13.0 against docling-core 2.110.0: `python3 benches/docling-contract/conformance.py --binary target/debug/examples/docling_export`. The `docling` feature (on by default) adds `docling::convert_path`/`convert_bytes`, `DoclingDocument::export_to_doctags`, and the Rust types generated from the committed schema; `--no-default-features` builds without it. The schema, its provenance and the measured per-format receipt are in [`benches/docling-contract/`](benches/docling-contract/README.md).

## Why one crate for this

Document conversion in an agent or RAG pipeline usually means one of three shapes, each with a cost:

- **Shelling out** to pandoc or MarkItDown per file: each call pays process startup, and MarkItDown also pays Python startup.
- **GPU document-AI** (marker, MinerU, docling): gigabytes of weights per tool, GPU capacity to serve them, and documents leaving the machine unless you self-host the stack.
- **Copyleft or commercial licences** in the middle of a proprietary pipeline: pandoc and Poppler are GPL, PyMuPDF is AGPL-or-commercial, marker's weights are OpenRAIL-M with commercial thresholds.

`superdocuments` is the fourth shape: one Apache-2.0 crate, linked into your process, converting Office/ODF/EPUB/RTF/CSV/HTML/LaTeX/PDF-text, with a repeat-read cache for the same bytes. No GPU, no weights, no network, no data egress. Each format is weaker than the best specialist somewhere — the [format matrix](#format-matrix) says where, per row.

## What it does

**Office and ODF documents** — DOCX/DOCM (headings, lists, bold/italic, hyperlinks, nested tables, footnotes and endnotes), PPTX (slides in presentation order, body, tables, speaker notes), XLSX/XLSM (sheet names in tab order, dates from number formats, rich strings), XLSB (cached cells and shared strings), legacy XLS (BIFF via the in-repo `sheetfold/` fork), ODT/ODP/ODS. `document::extract_images` returns the embedded pictures of all of the above with media type, size and alt text.

**PDF** — native in-process text extraction to Markdown (`pdf::extract_markdown`, page-wise or whole file), embedded-image listing and bytes (`pdf::extract_images`; JPEG unchanged, Flate re-encoded as PNG), outline, and a JSON geometry side-channel. Optional OCR fallback calls external `tesseract` for scanned pages, feeding it the page's embedded image at its native resolution (no renderer, no resampling).

**Web and markup** — HTML to Markdown in one pass over the bytes with no DOM tree (`html::to_blocks`, `html::to_markdown`); EPUB via manifest and spine; CSV with delimiter guessing and BOM handling; RTF read/write with code-page handling (Mac Roman, Shift_JIS, GBK, Big5, EUC-KR and more); reStructuredText to Pandoc-flavoured Markdown (`rst`, with sections, list types, grid and simple tables, directives and roles).

**Research formats** — a bounded LaTeX reader (`latex::parse` → sections, lists, tables, math kept as TeX, figures with captions and labels), BibTeX/BibLaTeX (`bibtex::parse` → `Bibliography`, round-trip writer, CSL-JSON export), arXiv e-print tarballs (`arxiv_source::read_eprint` → document, bibliography, figure image bytes; no network), and MathML to TeX.

**Structured APIs, not just Markdown** — parsers return typed data first: `Worksheet`, `RtfDocument`, `latex::Document`, `Bibliography`, `Book`, `HtmlDocument`, and `graph::DocumentGraph` (a document-level graph with reading order) for the PDF path.

**Repeat-read caching and streaming** — `DocumentCache::convert` keys a lifted document by a caller-supplied identity and renders Markdown straight to a `Write` sink on cache hits; `convert_streaming` is the one-shot write-through path. See the [cache benchmark](#benchmarks).

## Benchmarks

The performance numbers that used to be on this page are in [docs/BENCHMARKS.md](docs/BENCHMARKS.md). Their receipts (the harness and result files) are in a separate repository that is not public, so they cannot be checked from this repository. Do not quote them as verified. To measure on your own files, run the `sd_convert` example (see Quick start) under your own timer.

## Format matrix

Full detail — what each path reads, what comes out, the evidence behind each claim and the limits — is in [docs/FORMATS.md](docs/FORMATS.md). The matrix as of 0.9.0:

<details>
<summary><strong>Formats, outputs and known limitations (from reading the source; the test suite was not run when this table was first prepared)</strong></summary>

| Format | Markdown | Structured output | Images | OCR | Known limitations |
|---|---|---|---|---|---|
| DOCX, DOCM | `document::convert_bytes` / `convert_path` / `convert_streaming` | None public | `document::extract_images` returns the pictures (name, media type, size, first referencing part, alt). Markdown shows each one as `![alt](media/<name>)` where its drawing is | No | Headings from the document's styles (outline level, `heading N`, `Title`), bullet and numbered lists, bold and italic, hyperlinks with targets, tables (`gridSpan`, `vMerge`, nested tables flattened), footnotes and endnotes; tracked deletions omitted. Chart and diagram text is appended. Not read: headers, footers, comments, list start overrides, underline, colour. Tested with python-docx, LibreOffice and hand-built XML; no Word-written file |
| PPTX | `convert_bytes`, `convert_streaming` | None public | `extract_images` returns the pictures, with the slide that places them. Markdown shows each as `![alt](media/<name>)` in its slide | No | Slides in presentation order (`sldIdLst`), numbered by position, under `## Slide N: Title`. Body paragraphs, explicit bullets, hyperlinks, tables and speaker notes; footers, dates and slide numbers dropped. Not read: charts, SmartArt, comments, bullets that only the layout supplies. Tested with python-pptx and LibreOffice; no PowerPoint-written file |
| XLSX, XLSM | `convert_bytes`, `convert_streaming` | `xlsx::read_workbook`, `xlsx::read_sheet` return `Worksheet { index, name, rows }` | `extract_images` (pictures in drawings, then `xl/media`). Not in the Markdown | No | Sheets use the workbook's names in tab order (`Sheet N` only without a workbook part). Dates and times follow the cell's number format (1900 and 1904 epochs), booleans are `TRUE`/`FALSE`, inline and rich strings are read, uncalculated formulas show as `=formula`. Numbers are shown as their number format shows them: `General` and fixed decimals after Excel's rounding to 15 significant digits (`4.0999999999999996` shows `4.1`), thousands separators, percent, quoted/escaped literals, sections, and date and time codes (`mmm-yyyy` shows `Sep-2026`). Not implemented, and shown as stored (dates in ISO form): conditions, fractions, scientific notation, eras and the locale-dependent built-in formats (ids 14, 22, 27 to 36, 41 to 44, 50 to 58). `xlsx::read_workbook_typed` returns each cell's display text and typed value (`CellValue`: number with its stored text, date serial with its ISO form, ...). Not read: merged cells, hidden state, comments, charts. Tested with openpyxl and LibreOffice; no Excel-written file |
| XLSB | `convert_bytes` | None public | Not extracted | No | Cached scalar cells and shared strings only; formulas and styles are not reconstructed (comment in `document.rs`). Sheet names read from `xl/workbook.bin` |
| XLS (legacy) | `convert_bytes`, `convert_streaming` | None public | Not extracted | No | Same Markdown shape as XLSX: `## <sheet>` per worksheet in tab order, error cells as Excel error text (`#DIV/0!`), booleans, formula results (the stored value). Dates and times follow the cell's format as sheetfold classifies it. Charts and chart sheets are skipped, hidden sheets are kept. Tested with LibreOffice output (checked against its XLSX export) and sheetfold's BIFF fixtures; no Excel-written file |
| DOC, DOT (legacy Word) | `convert_bytes`, `convert_path` (`doc::convert`) | None public | Not extracted | No | The main story's text from the OLE compound file: Word 97-2003 piece table (8-bit and UTF-16 pieces), Word 6/95 by its text range, field results without field instructions, table cells as Markdown tables (a row ends at an empty cell mark, so a row whose last cells are empty can merge with the next). No styles, so no headings, lists or emphasis; headers, footers, footnotes, text boxes, comments and pictures are not read. Encrypted files and OLE files that are not Word documents give a named error. The content is sniffed: RTF and OOXML saved as `.doc` go to their readers. Tested on the Register's 21 `.doc` downloads (7 are OLE and use this reader, 14 are OOXML under a `.doc` name and go to the DOCX reader) against LibreOffice's text export |
| ODT, ODP | `convert_bytes` (same reader for both) | None public | `extract_images` (`Pictures/`, alt from `svg:desc`). Not in the Markdown | No | `text:p` and `text:h` only; every heading becomes `##`. No list, table or image handling in the code. ODP slides are not separated |
| ODS | `convert_bytes` | None public | `extract_images` (`Pictures/`). Not in the Markdown | No | One `## <table name>` section per sheet. Repeated empty columns are capped at 16,384. A cell that carries a typed value (`office:value`, `office:date-value`, ...) is read from the attribute alone; the display text in its `text:p` is ignored. Before this was fixed, such a cell came out twice (42 as 4242) |
| EPUB | `convert_bytes` (every `.xhtml`/`.html` entry, sorted by file name); `epub::extract_text` (spine order) | `epub::read` returns a `Book` (manifest, spine, title) | Image references as `![alt](src)` in the Markdown; `extract_images` returns each manifest image with the XHTML document that shows it | No | `convert_bytes` does not follow the spine. `epub::read` requires `META-INF/container.xml`. No CSS, fonts, scripting or DRM handling ([docs/EPUB.md](docs/EPUB.md)) |
| RTF | `convert_bytes`; `rtf::parse`, `rtf::to_text`, `rtf::to_markdown`, `rtf::to_rtf`, `rtf::markdown_to_rtf` | `rtf::RtfDocument`: metadata, blocks (paragraph, list item, table), hyperlinks, footnotes, optional headers and footers, warnings | Pictures (`\pict`, `\shppict`) are skipped; `\object` shows its `\result` | No | Bold, italic, strike, headings (outline level, style or large bold text), lists from `\listtext`, nested tables, `HYPERLINK` fields, footnotes, code pages from `\ansicpg`, `\fcharset` and `\cpg` (including Mac Roman, Shift_JIS, GBK, Big5, EUC-KR and UTF-8 escapes). Not supported: underline and colour in Markdown, font names, revision marks, fields other than `HYPERLINK`, right-to-left reordering, numbering without `\listtext` (shown as bullets), Symbol-font glyphs other than the bullet, and code pages `encoding_rs` lacks (reported as warnings). Bad headers and exceeded limits are errors; other damage is reported as warnings. See the limits note in `CHANGELOG.md` |
| LaTeX (`.tex`, fragments and documents) | Not routed by `convert_bytes`. Use `latex::parse` with `latex::render_markdown`, `render_text` or `render_html` | `latex::Document`: title, authors, abstract, sections with numbers, lists, tables, display and inline math as TeX, figures with captions, labels and image candidates, citations, `thebibliography` items, labels and warnings | Figures and subfigures are structured; `tikzpicture` is opaque. Math is kept as TeX and not rendered | n/a | Packages are not loaded; unknown commands keep their argument text with a warning. `\input` is read only through a `FileProvider`. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| BibTeX, BibLaTeX (`.bib`) | Not routed by `convert_bytes` | `bibtex::parse` returns a `Bibliography` with entries, `@string`, `@preamble`, `@comment` and warnings; `bibtex::write` round-trips; `bibtex::csl_json` exports CSL-JSON | n/a | n/a | Names, pages, dates, DOIs and URLs are parsed; `crossref` is followed up to 8 levels. Only the standard entry types are typed; others keep their fields. Bounds in `bibtex::Limits` |
| arXiv e-print (gzip tar or gzip TeX) | Not routed | `arxiv_source::read_eprint` takes bytes; returns the main document, bibliography and figures with their image bytes and detected formats | n/a | n/a | No network access. Absolute, `..` and backslash paths, links and CRC mismatches are errors. Non-UTF-8 source is decoded as Latin-1 with a warning |
| MathML | Not routed | `mathml::to_tex` (uses the TeX annotation when present) | n/a | n/a | Covers the common presentation elements; unknown elements keep their content with a warning |
| CSV | `convert_bytes`, `convert_streaming` | None public | n/a | No | First row becomes the header. Delimiter (`,` `;` or tab) is guessed from the first line. UTF-8 (BOM stripped) or UTF-16 with BOM only; other encodings are an error |
| HTML, HTM | `html::to_markdown`, `convert_bytes` | `html::parse` returns `HtmlDocument` (blocks with signature and links); `html::to_blocks`, `html::links` | Image references as `![alt](src)`; `data:` URIs and `<figure>` subtrees dropped | No | Input decoded as lossy UTF-8, no charset detection. `script`, `style`, `nav`, `header`, `footer`, `aside`, `form`, `head` and similar subtrees are dropped, so `<title>` is not emitted. `convert_bytes` passes an empty base URL |
| TXT, MD, MARKDOWN | `convert_bytes` returns the input as lossy UTF-8 | None | n/a | No | No processing |
| WebVTT (`.vtt`, `.webvtt`) | `convert_bytes`, `webvtt::Transcript::to_markdown` | `webvtt::Transcript` (cues with id, start, end, settings and text) | n/a | No | Cue settings and identifiers are kept in the structured form only; inline markup such as `<v Speaker>` is not interpreted; timestamps are checked for shape, not range |
| iCalendar (`.ics`, `.ical`, `.icalendar`, `.ifb`) | `convert_bytes`, `ical::Calendar::to_markdown` | `ical::Calendar` (properties and a component tree with parameters) | n/a | No | Recurrence is printed, never expanded; `TZID` is shown, not applied; non-UTF-8 is decoded lossily |
| Email (`.eml`) | `convert_bytes`, `email::Email::to_markdown` | `email::Email` (headers, body, attachment metadata) | Attachment metadata only | No | Outlook `.msg`, S/MIME/PGP parts and remote resources are not read; attachments are listed, not returned as bytes |
| PDF | `pdf::extract_file`, `pdf::extract_markdown`, `pdf::extract_pages_markdown` | `pdf::extract_with_format` (JSON), `pdf::extract_images` (page, size, colour space, JPEG bytes unchanged, Flate images as PNG), `pdf::geometry_from_transcode`, `pdf::outline`, `graph::DocumentGraph` | Output contains `![](img_N.png)` markers, where `N` is the PDF object number of the image, not a running index. With the `images` feature, `Document::images()` decodes embedded images and `PdfImage::to_png` encodes them; the crate does not write files | Optional: `pdf::extract_file_with_ocr` and `_options`, `extract_bytes_with_ocr_options` (needs `tesseract` on `PATH`; no PDF renderer is used). OCR is decided per page by `pdf::page_profile`: a page with no text, or whose images cover at least half of it while its text is under 0.4 alphanumeric characters per 1000 pt² (a scan with a stamp), is OCRed and keeps its stamp after the OCR text; other pages keep their native text. Images inside form XObjects and inline images do not count towards coverage | Parser filters: Flate, ASCII85, ASCIIHex, RunLength. No decryption code. 256 MiB input cap. `extract_with_format` page entries are placeholders (empty text, zero size) and its metadata is only the file size. Not verified: encrypted PDFs, reading order on multi-column pages. Page rasterisation is not implemented |

</details>

## Dependencies

Some dependencies are git repositories rather than crates.io packages. A clean build needs access to them; Cargo resolves optional dependencies into `Cargo.lock`, so `framefold` and `transcode` must be reachable even when their features are off.

| Dependency | Source | Pinned revision or version | Required or feature-gated | Purpose |
|---|---|---|---|---|
| `quick-xml` | crates.io | `0.42` | Required | XML parsing for OOXML, ODF and EPUB |
| `zip` | crates.io | `9` (`deflate` only) | Required | ZIP containers |
| `encoding_rs` | crates.io | `0.8` | Required | Code pages for RTF escapes (`src/rtf/charset.rs`) |
| `serde`, `serde_json` | crates.io | `1` | Required | Geometry types and JSON output in `pdf` and `graph` |
| `wirefold` | git, `webfold-ai/wirefold` | rev `98df8bfb8051fb24ca43ce3ddc446641684ef8f9` | Required (`syntax` feature) | Syntax codec (YAML surface) for Markdown front matter |
| `apeiron` | git, `webfold-ai/apeiron` | rev `1c3d4a1da565cde409f6f3cb343086aa6853eb9c` | Required | `apeiron::freq::Table` for the EPUB manifest index and the XLSX/XLSB path and relationship caches (zero-allocation `get_at(&str)`); `apeiron::map::hashtrinity::Table` is the hash map used by the cache, HTML extractor and PDF parser |
| `framefold` | git (see `Cargo.toml` for the URL) | rev `263c8e15baf1f301b0b21defb23ce1343d9f11ab` | Feature `framefold` (and `framefold-js`) | Re-exported as `frame_renderer` |
| `transcode` | git (see `Cargo.toml` for the URL) | rev `8e65c5afeb8adb9663511760b80e19156970207e` | Features `media-codecs`, `images` | Codec re-export as `media_codecs`; embedded PDF image decode and PNG encode |
| `sheetfold` (local) | `sheetfold/` in this repository | version 0.36.1 | Required | Path dependency with default features off, for the legacy `.xls` reader (`document::xls`); see below |

At run time, OCR needs the external `tesseract` program. It also used to need `pdftoppm` (Poppler, GPL); the OCR path now passes the page's own embedded image to Tesseract at native resolution instead, which is faster and more accurate, and keeps a GPL binary out of the pipeline. The legacy `pdf::to_markdown` adapter needs a `pdffold` executable (`PDFFOLD_BIN`, `PDFFOLD_MANIFEST` or `PATH`).

**Repository name versus package name.** A git dependency is named by repository URL, but Cargo uses the package name declared in the manifest there. The `apeiron` package is built from the `webfold-ai/apeiron` repository. The GitHub repository `webfold-ai/superdocuments` publishes the package `superdocuments`. The `sheetfold/` directory is part of this workspace: an in-house spreadsheet reader derived from tafia/calamine but re-based on this workspace's substrate (`sheetfold/APEIRON-FORK.md`). Its package is `sheetfold`, not `calamine`, so audits do not match it against upstream calamine's advisories.

## Cargo features

All are off by default.

- `framefold`, `framefold-js`: the optional renderer, exposed as `superdocuments::frame_renderer`.
- `media-codecs`: re-exports the Transcode codecs as `superdocuments::media_codecs`.
- `images`: embedded-image extraction in the PDF parser.

## Scope and non-goals

- It is a library. It has no server, no GPU model and no network access. OCR for scanned pages calls an external `tesseract` program if you enable it.
- Each format is weaker than the best specialist tool in some respect. See [docs/FORMATS.md](docs/FORMATS.md) for the limits of each reader.
- Known gaps:
  - PDF coverage is limited. Mixed born-digital and scanned pages, unusual PDF filters, and encrypted or object-stream variants need more fixtures and tests.
  - HTML parity fixtures and the public API are still being settled.
  - The test suite was not run in the environment that prepared the public-release changes, because the git dependencies are not reachable from there.
  - CI (`.github/workflows/ci.yml`) builds and tests default features only, so the feature-gated code is not exercised there.

## Build and test

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --all -- --check
```

The minimum supported Rust version is 1.89 (`rust-version` in `Cargo.toml`). At the repository root these commands cover the `superdocuments` package; the `sheetfold/` workspace member is built only with `-p sheetfold` or `--workspace`.

The README benchmark charts are regenerated from the published result tables with:

```sh
cd benches/readme-charts && cargo run   # writes docs/img/*.svg (charton)
```

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): inputs and outputs, main path, modules, caching, limits, optional features.
- [docs/EPUB.md](docs/EPUB.md): the EPUB reader.
- [docs/FORMATS.md](docs/FORMATS.md): one section per format with what it reads, what comes out, the evidence behind each claim and the limits.
- `docs/SETUP.md`, `RUN.md`, `EVAL.md` and `REPORT.md` describe a separate benchmark suite, not this crate's API.

## Licence

The crate is licensed under the Apache License, Version 2.0 (`LICENSE`). The `sheetfold/` sub-crate is MIT (`sheetfold/Cargo.toml`), and its upstream authorship is retained there.

## Attribution

The `sheetfold/` sub-crate is a modified copy of [calamine](https://github.com/tafia/calamine) by Johann Tuffe (MIT). Its licence and authorship are in `sheetfold/LICENSE-MIT.md`, and `sheetfold/APEIRON-FORK.md` records what changed. The benchmark section compares against pandoc, MarkItDown, Firecrawl's html-extractor and anydoc, each under its own licence. No code from them is included. Contributors are listed in [CONTRIBUTORS.md](CONTRIBUTORS.md). See also [CONTRIBUTING.md](CONTRIBUTING.md) and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

## Security contact

Report vulnerabilities privately. See [SECURITY.md](SECURITY.md). Do not open a public issue.
