## [Unreleased]

### Added

- The serve face binds the landed chunker: `POST /v1/chunk/{token_limit}` and the MCP `chunk` tool compose through the library's heading-aware chunker (Orca item 369) over the Markdown projection - no second chunk implementation in the service - with `tests/serve_mcp_e2e.rs` driving a real MCP handshake (initialize, tools/list, tools/call `convert` and `chunk` on a fixture file) against the real binary and proving the MCP chunk body equals the HTTP route's (Orca item 370 follow-up).
- The `http` source's address guard refuses three more classes: the whole this-network block (`0.0.0.0/8`, not only the unspecified address), the carrier-grade NAT shared range (`100.64.0.0/10`), and IPv6 addresses embedding an IPv4 literal of a refused class (the IPv4-compatible `::a.b.c.d` and NAT64 `64:ff9b::a.b.c.d` forms, classified as their embedded IPv4 address). `allow_private_addresses` keeps its semantics - the private classes as a whole, nothing else - and the choice is recorded in `docs/SERVE.md` (Orca item 370 follow-up).
- `DoclingDocument` renders: `export_to_yaml`, `export_to_text`, `export_to_vtt`, `export_to_latex` and `export_to_html_split_page` (the page-image half is a `PageImageSource` composition point for the page rasteriser), and `docling::chunk` - heading-aware, token-limited chunks as JSON with the documented `charclass-approx-v1` token approximation. `docs/FORMATS.md` carries the twelve-row output table matching docling's formats page and each render's round-trip-or-loss verdict (Orca item 369).
- The serve face (`superdocuments-serve` and `superdocuments-mcp`, behind the `serve` cargo feature): the OpenAPI-first HTTP conversion API (sync, async, batch, chunk; `http` and `file` sources with an address-class guard - scheme allow-list, resolved-address classification refusing loopback/private/link-local/unspecified/multicast and their IPv6 forms on every hop, a redirect-hop cap, a per-request timeout and a streaming size cap) and the MCP server over the same conversion code; the job store carries a stored-results budget and a per-result output cap. `docs/SERVE.md` is the operator checklist and the contract is served from `openapi/superdocuments-serve.openapi.json`.
- `benches/conversion/`: the conversion benchmark harness - `documents` (per-fixture latency against anydoc), `throughput` (1 to 64 workers, five configurations, against anydoc) and `pdf_text` (character error rate and latency against poppler's `pdftotext` and Tesseract run directly) - with its rerun receipts under `benches/rerun/2026-12-14/`. `docs/BENCHMARKS.md` quotes only those receipts, each with its command, fixtures, machine and date; the README's benchmark section summarises them, and `benches/readme-charts` redraws the charts from them.
- The copy-voice gate (`work/bin/copy_voice_gate.py`) runs in CI on the README, the benchmarks page and the docs.
- A CI job builds the benchmark harness from its committed lockfile.

### Changed

- `docs/BENCHMARKS.md`: the typed-document render latency table (Markdown, the typed build, YAML, html_split_page, text, WebVTT, LaTeX and chunks over the 106 `tests/fixtures` documents) with its receipt under `benches/rerun/2026-12-22/` (Orca item 369).
- README: the status blockquote is gone; the quick start goes through the `superdocuments` CLI and its typed options; the benchmark section carries the rerun's numbers and the limits are stated once. The benchmark-suite pages that linked only to private repositories (`docs/SETUP.md`, `RUN.md`, `EVAL.md`, `REPORT.md`) are removed, and every remaining link resolves for an anonymous reader.
- **OCR no longer needs Poppler.** `pdftoppm` (GPL) is gone from the OCR path: a scanned page is an
  image XObject in the file, so it is handed to Tesseract at its **native resolution** — PNG and JPEG
  unchanged, a CCITT G3/G4 stream wrapped in a one-strip 1-bit TIFF (Leptonica decodes it), 8-bit
  grey/RGB samples as a binary PNM. Measured against the old `pdftoppm -scale-to 2400` path on the
  shipped scanned fixtures, text-only F1 against each `.expected.txt`:

  | fixture | before | after | before ms | after ms |
  |---|---:|---:|---:|---:|
  | `scanned-text.pdf` | 1.000 | 1.000 | 897 | 346 |
  | `scanned-fuzzy.pdf` | 0.900 | **1.000** | 1 160 | 699 |
  | `mixed-native-and-scanned.pdf` | 0.800 | **0.973** | 2 156 | 680 |

  Faster because there is no renderer process, no PNG round-trip and no resampling; better because
  Tesseract sees the scan's own pixels instead of a 2 400 px rescale.
- `ImageEncoding::Ccitt` carries a CCITT G3/G4 stream with its `/DecodeParms`, and
  `images::tesseract_input` says which of the four forms Tesseract gets; `OcrOptions::max_image_dimension`
  no longer resamples (still range-checked, still set by webfold) and the JSONL `flamegraph` event is
  gone with the render stages it timed.

### Fixed

- The docling-json render of a PDF is deterministic: the document graph's Transcode geometry overlay
  picked its fallback bbox with `HashMap::values().next()`, whose iteration order std randomises per
  map instance, so the rotated-15deg fixture's render moved between runs (1,440 / 1,442 / 1,440
  compact characters in one process, 1,438 / 1,440 / 1,440 in a second; the bbox fields moved, found
  by the item 370 review's bbox probe). The fallback now takes the first non-empty span in Transcode's
  own order, and `tests/docling_json_determinism.rs` is the oracle: the same fixture rendered twice in
  one process and across two threads re-reads field for field with zero differing reads.

# Changelog
## [0.10.1] - 2026-12-15

### Dependencies

- superdocuments consumes apeiron v0.2.0 and wirefold v0.2.1 by tag (Orca item 426) (`ad68fe6`)

**Diff vs 0.10.0:** see the compare view, e.g. `git diff v0.10.0...v0.10.1`.

<!-- generated by caretakers-bump -->
## [0.10.0] - 2026-12-14

### Features

- **formats:** read WebVTT, iCalendar and MIME email (#92) (`c8ca11d`)
- **docling:** export DoclingDocument 1.13.0 JSON and Doctags (`ec062f3`)

### Bug Fixes

- **deps:** bump candle to 0.11 so the bench service resolves zip 9.8.1 (RUSTSEC-2026-0367/0368/0369/0429/0545/0546/0548/0549) (`355b41b`)
- clippy — move the tesseract-input helpers above the test module, drop a needless borrow (`5ed1ec8`)
- **security:** patch RUSTSEC-2026-0436 in calamine, drop chrono, candle 0.11 (`f3c8f06`)

### Dependencies

- pin transcode to its first tag v0.2.0 (Orca item 426) (`e581e71`)
- **deps:** bump the rust-dependencies group across 1 directory with 4 updates (#95) (`6c6598c`)
- **deps:** bump ossf/scorecard-action from 2.5.0 to 2.6.0 (#90) (`9d999fe`)
- **deps:** benches/ocr lock regenerated (rustls 0.23.45 -> 0.23.46), reconstructed from #55 and build-gated (`43ac329`)
- **deps:** sheetfold requirement bump, reconstructed from #58 and build-gated (`7cccf97`)
- **deps:** rstest 0.26 -> 0.29 in /sheetfold, reconstructed from #80 and build-gated (v3 on current main) (`8649a2c`)
- **deps:** sheetfold requirement bump, reconstructed from #60 and build-gated (`e70a716`)
- **deps:** bump github/codeql-action/analyze from 4.39.3 to 4.39.5 (`cc6d1ee`)
- **deps:** bump sigstore/cosign-installer from 4.1.2 to 4.1.4 (`cee0d31`)
- **deps:** bump github/codeql-action/upload-sarif (`8e27dc8`)
- **deps:** bump github/codeql-action/init from 4.39.3 to 4.39.5 (`def9c1c`)
- **deps:** bump actions/dependency-review-action from 4.9.0 to 5.0.1 (`da3192b`)
- **deps:** pin wirefold, framefold and the ocr bench to current default-branch revs (`3065b98`)
- **deps:** bump github/codeql-action/init from 4.38.2 to 4.39.3 (#59) (`b231f8d`)
- **deps:** bump github/codeql-action/upload-sarif (#61) (`8efb62d`)
- **deps:** bump github/codeql-action/analyze from 4.38.2 to 4.39.3 (#63) (`08c568a`)
- **deps:** bump actions/upload-artifact from 7.0.1 to 7.0.2 (#16) (`6016bf9`)
- **deps:** update sha2 requirement from 0.10 to 0.11 in /sheetfold (`483b9fe`)
- **deps:** bump rustls (`91b4ac3`)
- **deps:** converge framefold and transcode pins (`402111c`)
- **deps:** converge framefold and transcode pins (`35aa3c2`)
- **deps:** bump wirefold to 98df8bf (`8aeb858`)
- **deps:** converge wirefold/apeiron pins (`e30122e`)

### Chores

- README truth pass and a reproducible benchmark index (rerun receipts under benches/rerun/2026-12-14/) (#97) (`41d161e`)
- typed convert options, a superdocuments CLI and the browser config builder (#96) (`cf745fd`)
- record the WebVTT, iCalendar and email readers (#93) (`6da68e1`)
- delete the re-export-only features, point transcode at webfold-ai, drop the Ptyktos description (#94) (`f8b9d43`)
- adopt Developer Certificate of Origin 1.1 for contributions (`0731098`)
- show the social card (`d0dc154`)
- redraw social card on the Webfold brand (monochrome, hairline, folded paper) (`054b023`)
- rewrite README in plain English (`ae3c0f2`)
- **release:** tag the version main declares, with no private dependency (#70) (`4f27af6`)
- **release:** release on every push to main, not by hand (add-blaze-to-caretaker-s-GNzrVyKXElJBQ5b9zx5HaS) (`f74b867`)
- sangdb -> iotadb (files, identifiers, docs, deps) (`42e6188`)
- sangdb -> iotadb (docs and text only) (`51e3fa9`)
- correct advisory id in previous commit message (RUSTSEC-2026-0547, not -0549) (`a2c6548`)
- **ocr:** remove Poppler — hand Tesseract the page's own embedded image (`e678deb`)
- **ocr:** route a margined scan to OCR, and stop duplicating a stamp OCR already read (`0af9664`)
- WinAnsi base face, CTM rotation, and the OCR scale trade-off measured (`9745f32`)
- calamine -> sheetfold (our crate, not a calamine release) (`4fd58a9`)
- drop the machine-local [[patch.unused]] entries that cargo re-added to Cargo.lock (`0da0e72`)
- carry upstream's CFB fix verbatim, and stop calling our crate a vendored copy (`d51c6b3`)
- cargo fmt after the chrono removal (`05f985d`)
- marathondocbench's example path names the in-tree location (`caa2df1`)
- port the imported harness to the current superdocuments revision (`68727e8`)
- import superdocuments-bench into benches/ (history preserved) (`e60b87f`)
- merge main into the bindings branch (`298d80a`)
- a percent-encoded OPF href finds its archive entry (`015457e`)
- borderless Word tables; the 0.16 "before" of #36 had 0.25 word coverage (`5afac0d`)
- read the tables Word writes without rules as tables (`97fe2a1`)
- formats fixes found by the fidelity benchmark (ODP, RTF shapes, ODS, ODT, PPTX SmartArt) (`d336ab3`)
- close the merged office_real tests (`995816b`)
- the text of SmartArt diagrams is read (one bullet per node from the diagram data part) (`95e02ce`)
- two clippy lints in code this branch touches; CHANGELOG says what the PDF fix does not reach (`5dd7782`)
- the Tesseract fallback test runs where the tools are installed (`9352051`)
- a typed cell shows its display text (currency, percent, fixed decimals); a cell with content and number-columns-repeated fills that many columns (`6b1375b`)
- cells are shown the way their number format shows them (currency, thousands separators, percent, fixed decimals, date and time codes), with the engine the XLSX reader uses (`a2eb0e3`)
- text in a drawing shape or text frame is body text (\shpinst was skipped as an unknown destination) (`5dd11e0`)
- a span's edge whitespace is kept (a span holding one space separates the words around it) (`da6f878`)
- regressions fixed (`852fa69`)
- the real stamp-page fixture keeps every character Tesseract reads (`453c9b0`)
- slides, titles, nested bullets, tables, links and speaker notes instead of flat text (`f6dc80f`)
- two lines of cells set far apart are two rows, not one wrapped line (`e99c152`)
- simple tables as Pandoc 3.1.3 reads them (`7b4b99d`)
- apply number formats like the XLSX reader (`dd89e06`)
- one number formatter (numfmt), Excel's rounding and signs (`031bfae`)
- escape `<` and `>` only where Markdown reads them (`340c310`)
- Python and TypeScript (WebAssembly) bindings (`aaa49ed`)
- port the lane to Rust (fetch | subset | run | score) (`b4496dc`)
- the truncation note is there (`5d9c3ca`)
- hundred-page document parsing lane for the OCR path (`3065da8`)
- full evidence map (ptyktos-evals index, faultbox, sangdb-bench, spbench, relayfold-bench, memorybench, web-search-bench, agent-evals) (`749ff76`)
- repo map, correct incumbent-bench path; pin superdocuments by revision (`d79dfd4`)
- wire real Qwen2.5 inference path (`fb1850a`)
- 9 shipped + 3 ParseBench downloaded (`4bb79c3`)
- superdocuments-bench/ocr inference-stack harness (`c6b4ca4`)

**Diff vs 0.9.1:** see the compare view, e.g. `git diff v0.9.1...v0.10.0`.

<!-- generated by caretakers-bump -->

All notable changes to this project are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]


### Added

- WebVTT (`.vtt`, `.webvtt`) in `webvtt`: `parse` returns `Transcript { cues }` with each cue's id, start, end, settings and text; `to_markdown` writes one `[start --> end] text` paragraph per cue, and `NOTE`, `STYLE` and `REGION` blocks are skipped. Limits: 64 MiB input, 1,000,000 cues.
- iCalendar (`.ics`, `.ical`, `.icalendar`, `.ifb`) in `ical`: `parse` returns `Calendar { properties, components }` with folded lines unfolded and parameters kept; `to_markdown` renders VEVENT, VTODO, VJOURNAL and VFREEBUSY with their dates, people, location and description, and summarises VALARM. Limits: 64 MiB, 100,000 components, depth 32.
- MIME email (`.eml`) in `email`: `parse` returns `Email { headers, body, attachments }`, walking multipart trees, decoding base64 and quoted-printable, preferring `text/plain` and converting `text/html` through the HTML reader; attachments are listed by name, media type and decoded size. Limits: 64 MiB, 1,000 parts, depth 20.
- `superdocuments_bindings` workspace crate: Python (PyO3) and TypeScript/WebAssembly (wasm-bindgen) bindings for `convert`, `pdf_to_markdown`, `pdf_pages` and `worksheets`, tested against the built artifacts on the repository's own fixtures, including hostile input. No filesystem access and no OCR in the bindings. `apeiron` and `wirefold` pins move so the graph holds one apeiron that builds for `wasm32`.
- `pdf::page_profile` (`page_ocr_verdicts`, `pages_needing_ocr`, `classify_page`), `Document::page_geometry` and `pdf::extract_bytes_with_ocr_options`: OCR is decided per page. A page with no alphanumeric text, or a scan whose only text is a stamp (images cover at least half the page and fewer than 0.4 alphanumeric characters per 1000 pt²), goes to OCR; the other pages of the same file keep their native text.
- Legacy Word binary (`.doc`, `.dot`): `document::convert_bytes("doc", ..)` reads the main story's text natively (`src/doc.rs`), with named errors for encrypted files and non-Word content. `DocFormat::Doc`.
- Spreadsheet number formats (`src/ooxml/numfmt.rs`) and `xlsx::read_workbook_typed` (`CellValue`, `TypedCell`, `TypedWorksheet`): cells show what their number format shows; typed values stay available.

- Legacy `.xls` (BIFF) conversion through the in-repo `sheetfold/` crate, now a path dependency of the root crate (default features off). The output has the same Markdown shape as XLSX: one `## <sheet>` section per worksheet in tab order, error cells, booleans and formula results. `DocFormat::Xls` goes through `DocumentCache` and `convert_streaming`.

- `document::extract_images` and `ExtractedImage` (`src/media.rs`): the pictures of DOCX, DOCM, PPTX, XLSX, XLSM, ODT, ODP, ODS and EPUB, with name, media type (from magic bytes), header size for PNG, JPEG, GIF and BMP, first referencing part and alt text. Limits and zip safety are described in the function's doc comment.
- DOCX and PPTX Markdown writes each picture as `![alt](media/<name>)` where its drawing is. The alt text is the drawing's `descr`; a drawing without a picture still gets its description as text, as before.

### Added (Pandoc compatibility)

- `src/citeproc/`: a CSL citation processor with Pandoc's citation syntax (see `docs/CITEPROC.md`); `bibtex::csl_json_pandoc` and `bibtex::looks_like_biblatex`.
- `src/rst.rs`: a reStructuredText reader (`.rst`), on the shared tree in `src/ast.rs`.
- `src/ooxml/omml.rs`: Office Math to TeX in DOCX; DOCX block quotes, code blocks, strike, super/subscript, internal links, list start and numbering style, and Title/Author/Date as YAML metadata.
- `latex::RenderOptions::pandoc` (used by `convert_bytes`): LaTeX as Pandoc reads it (YAML metadata, heading levels, `[@key]` citations, reference links, definition lists, table and figure captions, super/subscript, theorem layout). `latex::Section::division`, `latex::Inline::{Sup, Sub, Strike}`.
- `benches/pandoc-compat`: the benchmark (README there), `tests/pandoc_compat_golden.rs`.

### Changed (Pandoc compatibility)

- `convert_bytes` for `.tex` now writes the Pandoc layout above (a document title is YAML metadata, not a level-1 heading; sections start at level 1). Callers of `latex::render_markdown` are unchanged (`RenderOptions::pandoc` is off by default).
- HTML and EPUB keep footnote back-links as links in HTML, drop the EPUB title page, and read `<span class="math">` as math only when it holds TeX.

### Changed

- A valid Office package handed to the converter of another format is now an error, not empty Markdown: a `.docx` converted as `xlsx`, `pptx` or `epub`, an `.xlsx` as `docx` or `pptx`, and so on. The DOCX, XLSX and PPTX readers check the root element of the package's main part (`document`, `workbook`, `presentation`); an XLSX with no worksheet, a package with no presentation part and no slides, and an EPUB zip with no package document and no content documents are errors.
- Code: Clippy with warnings denied passes on Rust 1.89 (38 findings: dead `&& false` conditions removed, identical branches merged, three unused functions removed, a few char patterns and collapsible `if`s). No other behaviour changes.
- Minimum supported Rust version is 1.89 (`rust-version`, CI, release and supply-chain workflows). The git dependencies `apeiron` and `wirefold` require 1.89, `sheetfold`, `zip` and `encoding_rs` require 1.88, so the previous 1.85 pin could not build.

- The root crate depends on `sheetfold` (path). The lockfile gains that one edge; no new crates.

### Fixed

- Citations in Pandoc Markdown (`citeproc::markdown::parse_citations`): an indented code block (four spaces or a tab after a blank line, outside lists, definitions, footnotes and quotes) holds no citations, and `[@a][ref]` is a reference link whose text is the in-text citation `@a`, as `pandoc --citeproc` 3.1.3 reads them. Both were written in the parser behind a condition that was always false and so never took effect.
- XLSX: a stored double is shown to 15 significant digits like Excel (`4.0999999999999996` is `4.1`, `0.30000000000000004` is `0.3`), and dates with a custom format show as formatted (`Sep-2026`, not `2026-09-01`). This changes the Markdown for such cells; the stored text is in `CellValue::Number::raw`.
- DOCX: an embedded picture object (`Word.Picture.8`, `Paint.Picture`, `PBrush`) no longer leaves an `Embedded object: Word.Picture.8` line; other embedded objects keep it.
- PDF: a scanned page carrying only a stamp is OCRed instead of returning the stamp (see Added).
- PDF native extraction: a page whose `/Contents` is an indirect reference to an array of content streams (`/Contents 13 0 R`, `13 0 obj [14 0 R 15 0 R] endobj`, as Aspose.Pdf 10.1.0 writes it) now yields its text. Before, such pages read as empty and callers fell back to OCR. On the 60 PDFs of the Federal Register's "Census and Statistics" titles, 34 returned under half of poppler's words before the fix and none after. Regression tests: `tests/pdf_contents_indirect_array.rs`.
- `sheetfold` CFB reader: a truncated sector, a sector past the end of the file, a short directory entry, a header-driven allocation larger than the file, and a FAT chain that cycles or leaves the FAT now give errors instead of panics, aborts or endless loops. A BIFF dimensions record no longer reserves gigabytes up front.
- Markdown output: `<` is escaped only before a letter, `/`, `!` or `?` and `>` only at the start of a line, so an entity reference in ODT, RST, HTML or EPUB text (`x &lt; y &gt; z`) comes out as `x < y > z`, as in the DOCX and XLSX output. Before, every `<` and `>` was backslash-escaped. The assertion in `tests/office_real.rs` that had been loosened to ignore backslashes is back to the plain text.
- XLSX: one number formatter. The plain-number path of #35 ran before `numfmt` and rounded the binary value (`2.675` under `0.00` gave `2.67`, Excel `2.68`), dropped the minus of `-0.04` under `0.0` (Excel `-0.0`), ignored the sections of `0;(0)` and read `?` as `0`. Every number format now goes through `numfmt`, which also pads `?` with a space and `0#` / `#0#` with a zero by placeholder position. The `-0.04` case of `tests/display_fixes.rs` is restored.
- XLS: the reader applies number formats like the XLSX reader (`Xls::cell_number_format` in `sheetfold/` returns the format id and code of a numeric cell). An elapsed-time cell (`[h]:mm:ss`) prints `255:10:10` in both readers, and `tests/xls.rs` again requires the two outputs of `date_1904` to be equal.
- PDF native extraction: two lines that each hold cells more than two ems apart (a two-column key, the rows of an unruled list) are two rows, not one wrapped line. On the Federal Register set (42 born-digital PDFs with a Word reference) merged lines per page fall from 2.53 to 2.28 with spurious breaks unchanged at 0.82; opendataloader-bench stays at 0.7601 and the olmOCR sample at 42.3 %. The merged lines that remain after this change are mostly the cells of Word tables, which the next entry reads as tables.
- RST: simple tables are read as Pandoc 3.1.3 reads them (a header line then a border, rows to the first border followed by a blank line, a one-column border closes nothing, a column runs to the start of the next, an indented cell is a block quote). `Middle` is no longer cut to `Middl`.
- PDF native extraction, tables Word writes without rules (`word_table_candidates`): at least three lines of cells set more than two ems apart whose columns repeat down the block (left-aligned, right-aligned or centred), with the wrapped lines of a cell between the rows, become a `<table>`. Dot leaders end a cell (an endnote's `s 3 ..... am No 33`), a line of six or more short cells is a table row of its own, a contents list (entries ending in a page number) stays paragraphs and is no longer written as headings, a header row under a title is not joined to the title, and a borderless block of justified prose (cells that start anywhere) is no longer read as a table. A table written to the page now takes every line of its span: the lines after the first wrapped line were left outside it as a second copy of the text. Federal Register of Legislation set (42 born-digital PDFs, `linebreaks.py`): merged lines per page 2.28 to 1.07 (0.54 before #36, which read the tables as separate lines but joined nothing: 19.8 spurious breaks per page; the 0.16 that #36 quoted as "before" came from an output with word coverage 0.25), spurious breaks 0.82 to 0.78, word coverage 0.92 to 0.87 (the words of tables are not in the running text). opendataloader-bench overall 0.7601 to 0.7725 (NID 0.8744 to 0.8800, TEDS 0.3757 to 0.4376, MHS 0.5736 to 0.5863); olmOCR sample (native, non-math groups) 42.3 % to 42.7 % with no test lost (table tests 19 to 22 of 148).

## [0.9.1] - 2026-11-13

### Changed

- `wirefold` and `apeiron` move to `98df8bfb8051` and `1c3d4a1da565`, the revisions the rest of the webfold graph (iotadb, transport, relayfold, servelet) is built on, so a consumer resolves one copy of each. No API or output change in this crate.

## [0.9.0] - 2026-11-09

### Added

- `src/ooxml/`: shared OOXML helpers (local-name matching, relationship reading, package-safe path resolution) and new DOCX, PPTX and XLSX readers. DOCX: headings from styles, lists from `numbering.xml`, bold and italic, hyperlinks, footnotes and endnotes, tracked deletions omitted, nested tables, merged cells. PPTX: presentation order, notes, tables. XLSX: workbook sheet names in tab order, dates from number formats, booleans, rich and inline strings.
- RTF: a merged cell written through `\cellx` edges keeps its columns; an outline-numbered heading stays a heading.

### Changed

- `convert_streaming` and `DocumentCache` use one implementation per format for DOCX, PPTX and XLSX (the separate streaming and cache-lift code for DOCX and XLSX was removed; `LiftedDoc` is CSV-only).
- `hashtrinity` is pinned to a revision that exists upstream.
- Version 0.9.0, so a dependent can pin `tag = "v0.9.0"`; a tag keeps the commit reachable, which a revision on a branch does not once the branch is squash-merged.

### Fixed

- Every XML reader dropped the character an entity reference stands for (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, numeric references).


### Added

- RTF reading and writing in `superdocuments::rtf`. `rtf::parse` returns an `RtfDocument` (metadata, paragraphs, list items, nested tables, hyperlinks, footnotes, optional headers and footers, warnings). `rtf::to_text` and `rtf::to_markdown` render it. `rtf::to_rtf` and `rtf::markdown_to_rtf` write ASCII-only RTF.
- RTF code pages: `\ansicpg`, `\fcharset`, per-font `\cpg`, Mac Roman, the Symbol-font bullet, and double-byte or UTF-8 sequences split across `\'hh` escapes.

RTF limits: input and output are each limited to 128 MiB, and group nesting to 256 levels. These are `rtf::Limits`, and exceeding one is an error. The reader keeps the whole document in memory and does not stream. Not supported: underline and colour in Markdown, font names, pictures, revision marks, fields other than `HYPERLINK`, right-to-left reordering, and code pages that `encoding_rs` does not provide.

- LaTeX reading in `superdocuments::latex`: a bounded reader (not a TeX engine) with macro expansion under limits, sections and numbering, lists, tables, math kept as TeX, figures (captions, labels, `\includegraphics` candidates, subfigures, opaque `tikzpicture`), citations linked to `thebibliography` or a supplied `Bibliography`, and text, Markdown and HTML renderers. `\input` is read through a `FileProvider`.
- BibTeX and BibLaTeX in `superdocuments::bibtex`: reader with warnings, typed names, pages, dates, DOI and URL parsing, a round-tripping writer, and CSL-JSON export. `crossref` is followed with a cycle stop.
- `superdocuments::tex_text`: TeX accents, letter commands and symbols to Unicode, shared by the BibTeX and LaTeX readers.
- `superdocuments::arxiv_source::read_eprint`: reads an arXiv e-print from bytes, with archive safety limits (path, link, CRC, size, entry count and compression ratio), main-file selection, `\input` inlining from the archive, bibliography collection, and figure image bytes with magic-number format detection. No network access.
- `superdocuments::mathml::to_tex`: MathML to TeX for the common presentation elements, using the TeX annotation when present.
- `superdocuments::pdf::extract_images`: lists embedded image XObjects per page. JPEG data is returned unchanged; 8-bit gray and RGB Flate images are written as PNG (stored deflate, uncompressed). Page rasterisation is not implemented.

Measured: the BibTeX reader and the LaTeX reader were checked by 30 and 29 hand-made mutants (BibTeX 30 of 30 detected; LaTeX 27 detected, 2 equivalent). Against pandoc 3.1.3 on 16 LaTeX and 5 BibTeX fixtures, structural counts agree except for one starred figure environment, and pandoc fails on three BibTeX inputs (see `benches/latex-vs-pandoc/`). Parse-and-render takes 0.02 to 0.4 ms in process on these fixtures. Poppler's `pdfimages` agrees on the PDF fixtures (`benches/pdf-images/`).

Not wired: `convert_bytes` does not accept `tex`, `latex` or `bib`. The new APIs are feature-free and are used directly.

### Changed

- `convert_bytes("rtf")` now returns Markdown rather than plain text. Headings, bold, italic, lists, tables and links are rendered, and Markdown-significant characters are escaped. Text after the document's closing brace is dropped. `\line` is a line break, not a paragraph.
- Truncated or unbalanced RTF no longer fails the conversion. The reader keeps what it can and records warnings (`rtf::parse`). A bad header still returns an error.
- Documentation: README opening, format matrix and dependency table rewritten from the source; added `docs/ARCHITECTURE.md`; repository links point at `webfold-ai/superdocuments`; removed statements the code does not support (cache keying, EPUB panic containment, test counts, timings).
- Prepared the repository for public release: README rewritten to match the code, governance files, CI, supply-chain and release workflows, and `deny.toml`.

## [0.8.1]

Earlier history is in the git log.
