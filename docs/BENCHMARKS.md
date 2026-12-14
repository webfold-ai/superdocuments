# superdocuments benchmarks

Every number on this page is read from a report committed under [`benches/rerun/2026-12-14/`](../benches/rerun/2026-12-14/README.md), produced by a program in [`benches/conversion/`](../benches/conversion/README.md) in one named environment on committed fixtures. The rerun was started 2026-12-14 (UTC) at commit `dc5779362199`: main `cf745fd` plus the benchmark harness and documentation, with no library change beyond four doc comments. Incumbents: anydoc 0.2.5 (`6feb6c2`, its `main`), poppler's `pdftotext` 25.03.0, Tesseract 5.5.0. Absolute times and rates belong to that machine; the ratio between two tools is what carries to yours.

## Document conversion latency against anydoc

Anydoc's public fixture corpus (45 documents in ten formats: DOCX, PPTX, XLSX, XLS, XLSB, ODS, ODT, EPUB, RTF and CSV). Superdocuments converted 45 and anydoc 45 of the 45; 45 were converted by both and form the corpus medians.

| Corpus | Tool | Hot median per fixture | Cold median per call | Converted |
|---|---|---:|---:|---:|
| 45 public documents, in process | superdocuments | **18.8 µs** | 0.53 ms | 45/45 |
| | anydoc 0.2.5 | 38.4 µs | 0.58 ms | 45/45 |

Hot: the same bytes converted 20 times back to back with the output consumed by `black_box`, the mean taken, and the median of 7 such means after 2 warm-up calls, the runner pinned to one logical CPU. Cold: the runner binary started fresh per call (`one <tool> <path>`), the OS page cache warm. Anydoc over superdocuments: **2.0× hot, 1.1× cold**. Per fixture the spread is wide (`docx/handmade-math.docx`, `epub/handmade-math.epub` convert faster under anydoc; CSV files run 48× to 152× faster here), so the corpus median is the figure and the per-fixture table is below. Conversion success is the only quality term here; per-format fidelity is in the [format matrix](FORMATS.md).

Receipt: command `taskset -c 0 documents --fixtures <anydoc>/tests/fixtures --out documents.json --manifest documents-fixtures-sha256.txt --warmup 2 --samples 7 --iterations 20` (pinned to one logical CPU, the first the container allows); fixtures: `firecrawl/anydoc` at `6feb6c2aedd6`, sha256 of every file in [`documents-fixtures-sha256.txt`](../benches/rerun/2026-12-14/documents-fixtures-sha256.txt); machine: an ephemeral unprivileged LXC container (Debian GNU/Linux 13 (trixie)), 4 vCPUs (cpulimit 4; host cpuset 0,7,12,14) of a 12th Gen i7-12700KF, 6,144 MB memory, rustc 1.97.0; raw output: [`documents.json`](../benches/rerun/2026-12-14/documents.json) and [`documents.log`](../benches/rerun/2026-12-14/documents.log).

<details>
<summary>Per fixture (hot median, in process, µs)</summary>

| Fixture | superdocuments | anydoc | anydoc / superdocuments |
|---|---:|---:|---:|
| `csv/handmade-quoted.csv` | 0.56 | 56.26 | 101.0× |
| `csv/handmade-semicolon.csv` | 0.36 | 54.29 | 152.3× |
| `csv/handmade-utf16.csv` | 0.42 | 55.29 | 130.5× |
| `csv/sheet.csv` | 1.43 | 69.39 | 48.5× |
| `docx/handmade-altpath.docx` | 22.30 | 32.24 | 1.4× |
| `docx/handmade-blockstyle.docx` | 27.47 | 48.91 | 1.8× |
| `docx/handmade-manyrefs.docx` | 67.34 | 129.11 | 1.9× |
| `docx/handmade-math.docx` | 36.72 | 35.08 | 1.0× |
| `docx/handmade-numbering.docx` | 66.34 | 160.01 | 2.4× |
| `docx/handmade-ole.docx` | 18.77 | 24.28 | 1.3× |
| `docx/handmade-outline.docx` | 17.98 | 27.97 | 1.6× |
| `docx/handmade-rich.docx` | 39.97 | 92.16 | 2.3× |
| `docx/handmade-strict.docx` | 17.91 | 25.07 | 1.4× |
| `docx/handmade-tables.docx` | 19.72 | 28.16 | 1.4× |
| `docx/text.docx` | 251.73 | 617.34 | 2.5× |
| `epub/book.epub` | 74.49 | 201.31 | 2.7× |
| `epub/handmade-css-links.epub` | 51.26 | 101.80 | 2.0× |
| `epub/handmade-features.epub` | 47.02 | 77.06 | 1.6× |
| `epub/handmade-math.epub` | 36.49 | 31.36 | 0.9× |
| `ods/handmade-durations.ods` | 7.51 | 20.77 | 2.8× |
| `ods/handmade-gaps.ods` | 11.73 | 62.89 | 5.4× |
| `ods/sheet.ods` | 30.43 | 307.07 | 10.1× |
| `odt/handmade-blockstyle.odt` | 15.86 | 20.63 | 1.3× |
| `odt/handmade-defaults.odt` | 11.91 | 15.81 | 1.3× |
| `odt/handmade-lists.odt` | 12.03 | 16.81 | 1.4× |
| `odt/handmade-manifestcomment.odt` | 3.73 | 9.01 | 2.4× |
| `odt/handmade-math.odt` | 13.48 | 27.83 | 2.1× |
| `odt/text.odt` | 290.31 | 487.62 | 1.7× |
| `pptx/handmade-altpath.pptx` | 16.79 | 21.60 | 1.3× |
| `pptx/handmade-inherit.pptx` | 39.59 | 75.86 | 1.9× |
| `pptx/handmade-links.pptx` | 28.69 | 41.93 | 1.5× |
| `pptx/handmade-math.pptx` | 30.93 | 57.86 | 1.9× |
| `pptx/handmade-order.pptx` | 24.48 | 38.37 | 1.6× |
| `pptx/handmade-strict.pptx` | 17.84 | 24.83 | 1.4× |
| `pptx/pres.pptx` | 216.90 | 545.52 | 2.5× |
| `rtf/handmade-bin.rtf` | 9.70 | 32.66 | 3.4× |
| `rtf/handmade-blockstyle.rtf` | 3.79 | 10.70 | 2.8× |
| `rtf/handmade-cocoa.rtf` | 6.86 | 27.80 | 4.0× |
| `rtf/handmade-math.rtf` | 3.71 | 31.83 | 8.6× |
| `rtf/handmade-merge.rtf` | 4.98 | 13.08 | 2.6× |
| `rtf/text.rtf` | 70.00 | 575.98 | 8.2× |
| `xls/sheet.xls` | 13.37 | 46.90 | 3.5× |
| `xlsb/handmade-sheet.xlsb` | 7.41 | 35.36 | 4.8× |
| `xlsx/handmade-merged.xlsx` | 19.61 | 28.36 | 1.4× |
| `xlsx/sheet.xlsx` | 84.50 | 304.83 | 3.6× |

</details>

## Throughput under concurrency

Documents per second summed over all workers, `high_repeat` workload (each worker walks a pool of 17 csv, xlsx and docx fixtures: 4,000 documents per worker, or 200,000 for the two cache configurations, which would otherwise finish in milliseconds), from a barrier start to the last worker finishing, on 4 vCPUs:

| Configuration | 1 worker | 4 workers | 16 workers | 64 workers |
|---|---:|---:|---:|---:|
| superdocuments, no cache (`convert_bytes`) | **18,419** | **62,480** | **72,219** | **85,036** |
| superdocuments, `convert_streaming` | 18,290 | 72,916 | 72,888 | 84,628 |
| superdocuments, cache + caller identity (`fingerprint_bytes`) | 7,326,946 | 29,334,700 | 26,920,919 | 83,651,578 |
| superdocuments, cache + caller BLAKE3 | 7,163,056 | 16,371,809 | 23,486,309 | 27,882,814 |
| anydoc | 7,766 | 29,120 | 30,482 | 29,646 |
| superdocuments over anydoc, no cache | 2.4× | 2.1× | 2.4× | 2.9× |

Peak resident set at 64 workers: no cache (`convert_bytes`): 26 MiB, `convert_streaming`: 29 MiB, cache + caller identity (`fingerprint_bytes`): 18 MiB, cache + caller BLAKE3: 17 MiB, anydoc: 69 MiB. The cache rows are the warm path (the same document converted more than once, as a server serving repeat requests does): each worker builds its own cache inside the timed region, and the identity (BLAKE3 or `fingerprint_bytes`) is computed once per fixture before the timed region. The `low_repeat` shape is in the report and is not quoted. Two more containers the same day, on the same library code, measured the same three programs: at `d22bd6cb3141` on 2026-12-14T20:52Z with the host cpuset 8,11,14,19 (before the table-order fix; cache cells at 4,000 documents): 67,975 against 28,709 docs/s at 64 workers (2.4×), and 18.6 µs against 38.9 µs for the pinned latency run; at `4e03468cd20e` on 2026-12-14T21:09Z with the host cpuset 6,7,17,19 (before the cache cells were lengthened): 48,327 against 18,884 docs/s at 64 workers (2.6×), and 18.7 µs against 38.7 µs for the pinned latency run. The absolute rate under 4 and more workers therefore moves with the four CPUs the host assigns from this hybrid processor (this run's cpuset is 0,7,12,14), while the ratio at 64 workers held between 2.4× and 2.9× and the PDF table, which is deterministic, was identical.

Receipt: command `throughput --fixtures <anydoc>/tests/fixtures --out throughput.json --workers 1,4,16,64 --docs-per-worker 4000 --cache-docs-multiplier 50`; fixtures: as above, the csv, xlsx and docx directories, 17 files; machine: an ephemeral unprivileged LXC container (Debian GNU/Linux 13 (trixie)), 4 vCPUs (cpulimit 4; host cpuset 0,7,12,14) of a 12th Gen i7-12700KF, 6,144 MB memory, rustc 1.97.0; raw output: [`throughput.json`](../benches/rerun/2026-12-14/throughput.json) and [`throughput.log`](../benches/rerun/2026-12-14/throughput.log).

## PDF to text against pdftotext

Eight fixtures from this repository's `tests/fixtures/`, each with its ground-truth `.expected.txt`; quality is the character error rate (alphanumeric-lowercase Levenshtein distance over the reference length; page markers dropped) and time is the median wall time per call over 5 samples of 2 calls after 1 warm-up. `superdocuments` is the shipped route (`pdf::extract_file_with_ocr_options`: native text first, Tesseract for the pages that have none); `pdftotext` is poppler's with `-layout -nopgbrk`, as a subprocess (process start-up included); `tesseract direct` rasterises every page at 200 dpi and recognises it with `--psm 3`. A missing CER means the tool produced no text.

| Fixture | superdocuments (shipped route) | native only | pdftotext | tesseract direct |
|---|---|---|---|---|
| borderless-table | 0.1 ms, 0.330 | 0.1 ms, 0.330 | 6.7 ms, 0.000 | 367 ms, 0.000 |
| mixed-native-and-scanned | 235 ms, 0.016 | 0.2 ms, 0.202 | 6.7 ms, 0.212 | 674 ms, 0.098 |
| reportlab-ascii85 | 0.1 ms, 0.282 | 0.1 ms, 0.282 | 6.7 ms, 0.000 | 369 ms, 0.000 |
| reportlab-invoice | 0.0 ms, 0.000 | 0.0 ms, 0.000 | 6.4 ms, 0.000 | 332 ms, 0.000 |
| rotated-15deg | 0.0 ms, 0.000 | 0.0 ms, 0.000 | 6.8 ms, 0.678 | empty |
| scanned-fuzzy | 236 ms, 0.698 | 0.4 ms, 0.581 | 7.8 ms, 0.628 | 337 ms, 0.023 |
| scanned-text | 100 ms, 0.000 | 0.2 ms, 0.955 | empty | 284 ms, 0.000 |
| two-column | 0.1 ms, 0.141 | 0.1 ms, 0.141 | 7.0 ms, 0.308 | 745 ms, 0.141 |

Under the shipped route Tesseract ran on 3 of the 8 fixtures (`mixed-native-and-scanned`, `scanned-fuzzy`, `scanned-text`), at 100 ms to 236 ms per call; the other 5 were read by the native parser in under 0.09 ms. The shipped route recovered text on all 8 with CER 0.000 to 0.698; `pdftotext` recovered 7 with CER 0.000 to 0.678, at 6.44 ms to 7.75 ms per call, and its error rate is the lower one on 3 fixtures (`borderless-table`, `reportlab-ascii85`, `scanned-fuzzy`).

Receipt: command `pdf_text --fixtures tests/fixtures --out pdf-text.json --manifest pdf-text-fixtures-sha256.txt --warmup 1 --samples 5 --iterations 2`; fixtures: `tests/fixtures/*.pdf` with their `.expected.txt`, sha256 in [`pdf-text-fixtures-sha256.txt`](../benches/rerun/2026-12-14/pdf-text-fixtures-sha256.txt); machine: an ephemeral unprivileged LXC container (Debian GNU/Linux 13 (trixie)), 4 vCPUs (cpulimit 4; host cpuset 0,7,12,14) of a 12th Gen i7-12700KF, 6,144 MB memory, rustc 1.97.0; raw output: [`pdf-text.json`](../benches/rerun/2026-12-14/pdf-text.json) and [`pdf-text.log`](../benches/rerun/2026-12-14/pdf-text.log).

### What moved against the earlier PDF table, and why

- The shipped route is behind `pdftotext` on 3 of 8 fixtures (`borderless-table` 0.330 against 0.000; `reportlab-ascii85` 0.282 against 0.000; `scanned-fuzzy` 0.698 against 0.628), ahead on 4 (`mixed-native-and-scanned` 0.016 against 0.212; `rotated-15deg` 0.000 against 0.678; `scanned-text` 0.000 against no text; `two-column` 0.141 against 0.308), equal on 1 (`reportlab-invoice`).
- On `borderless-table`, `reportlab-ascii85` the native parser returns text and no page qualifies for OCR, so by the routing rule (OCR for a page without a text layer, or a page that is mostly image under a thin text layer) the fallback does not run, and `pdftotext` reads the page at 0.000, 0.000. The 2026-10-14 table scored these 0.000: the native parser then returned nothing, Tesseract read them, and the distance function of the day let leading text through free.
- The fallback ran on 3 fixtures (`mixed-native-and-scanned`, `scanned-fuzzy`, `scanned-text`). Where it ran on a page `pdftotext` also reads, it scored 0.016 against 0.212, 0.000 against no text. On `scanned-fuzzy` it scored worse than Tesseract on the same page rasterised at 200 dpi (`scanned-fuzzy` 0.698 against 0.023): the fallback hands Tesseract the page's own embedded image at its stored resolution, while `tesseract direct` gives it a full-page raster.
- `two-column` scores at least 0.141 for every extractor that reads the whole page, because the reference text omits a sentence the PDF contains.

### What moved against the September throughput table, and why

Against the September receipt, the ratio at 64 workers moved from 7.1× to 2.9× and at one worker from 11.6× to 2.4×. The earlier receipt measured anydoc's August revision (`261fc25`) at 2,093 docs/s at one worker on its machine; this one measures 0.2.5 at 7,766 on this machine, while superdocuments converts at 18,419 here against 24,302 there. The absolute figures at 64 workers are those of 4 vCPUs; the earlier 169,282 came from a 32-logical-CPU host.

## Test suite at the measured commit

With the CI toolchain (1.89.0) at `dc5779362199`: `cargo test --locked` **647 passed, 0 failed, 0 ignored** (unit and integration tests), `cargo fmt --all -- --check` clean, `cargo clippy --locked --all-targets -- -D warnings` clean. With 1.97.0 the test count is 647 passed, 0 failed, 0 ignored ([`tests-1.97.log`](../benches/rerun/2026-12-14/tests-1.97.log)), and clippy reports the same three lints on this commit as on main `cf745fd` (`collapsible_match`, `while_let_loop` twice; the summaries are beside the logs). Raw output: [`tests.log`](../benches/rerun/2026-12-14/tests.log), [`fmt.log`](../benches/rerun/2026-12-14/fmt.log), [`clippy.log`](../benches/rerun/2026-12-14/clippy.log).

## Parser correctness, measured in this repository

- The BibTeX and LaTeX readers were checked with 30 and 29 hand-made mutants (BibTeX 30/30 detected; LaTeX 27 detected, 2 equivalent): [`benches/mutants/`](../benches/mutants/).
- Against pandoc 3.1.3 on 16 LaTeX and 5 BibTeX fixtures, structural counts agree except one starred figure environment; pandoc fails on three BibTeX inputs: [`benches/latex-vs-pandoc/`](../benches/latex-vs-pandoc/).
- `pdf::extract_images` image listings agree with poppler's `pdfimages` on the PDF fixtures: [`benches/pdf-images/`](../benches/pdf-images/).
- The exporter validates as a DoclingDocument 1.13.0 against docling-core 2.110.0 on every format fixture: [`benches/docling-contract/`](../benches/docling-contract/README.md).

## Numbers this page carried before 2026-12-14

Each of these stays off the page until it is re-measured here; its earlier receipt is public in webfold's repository.

| Number | Why it is not here | Earlier receipt (public) |
|---|---|---|
| HTML, 54 firecrawl/html-extractor fixtures: 4.2 µs against 17.7 µs | the HTML harness is not in `benches/conversion/` | [html-rust-cold-hot-2026-09-24.json](https://github.com/webfold-ai/webfold/blob/main/bench/results/html-rust-cold-hot-2026-09-24.json) |
| `webfold convert` 5.8 ms, pandoc 37 ms, MarkItDown 49,800 ms per call | measures the webfold CLI, not this crate | [document-vs-incumbents-2026-09-25.json](https://github.com/webfold-ai/webfold/blob/main/bench/results/document-vs-incumbents-2026-09-25.json) |
| Repeat-read cache: 3.6× (CSV), 4.0× (XLSX), 5.1× (DOCX) per format family | not re-measured as a per-format ratio; the cache configurations above are | [document-cache-cold-hot-2026-09-25.json](https://github.com/webfold-ai/webfold/blob/main/bench/results/document-cache-cold-hot-2026-09-25.json) |
| The markitdown column of the 2026-10-14 PDF table | markitdown is not an incumbent this harness installs; tesseract is re-measured above | [ocr-vs-incumbents-2026-10-14.json](https://github.com/webfold-ai/webfold/blob/main/bench/results/ocr-vs-incumbents-2026-10-14.json) |
| PDF CER 0.000 to 0.119 against pdftotext's 0.678 | measured on superdocuments `786e8bd` with the distance function corrected on 2026-11-13; superseded by the table above | [ocr-vs-incumbents-2026-10-14.json](https://github.com/webfold-ai/webfold/blob/main/bench/results/ocr-vs-incumbents-2026-10-14.json) |
| 27.7 µs against 155.5 µs; 169,282 against 23,948 docs/s at 64 workers; 5.6× and 7× | measured on other code (webfold `60ac8ce`, anydoc `261fc25`) and other machines (one pinned core of an i5-1340P; a 32-logical-CPU host); superseded by the tables above | [document-rust-cold-hot-2026-09-24.json](https://github.com/webfold-ai/webfold/blob/main/bench/results/document-rust-cold-hot-2026-09-24.json), [document-throughput-2026-09-25.json](https://github.com/webfold-ai/webfold/blob/main/bench/results/document-throughput-2026-09-25.json) |

The 2026-10-14 PDF CERs were computed with a distance whose first row was zero, so extra leading text was free; the correction is recorded beside that receipt.

## Rerun

From a checkout of this repository and one of `firecrawl/anydoc` at `6feb6c2aedd6`, with `poppler-utils` and `tesseract-ocr` installed:

```sh
cargo build --release --locked --manifest-path benches/conversion/Cargo.toml
B=benches/conversion/target/release
taskset -c <one logical cpu> $B/documents --fixtures <anydoc>/tests/fixtures --out documents.json --manifest documents-fixtures-sha256.txt --warmup 2 --samples 7 --iterations 20
$B/throughput --fixtures <anydoc>/tests/fixtures --out throughput.json --workers 1,4,16,64 --docs-per-worker 4000
$B/pdf_text --fixtures tests/fixtures --out pdf-text.json --manifest pdf-text-fixtures-sha256.txt --warmup 1 --samples 5 --iterations 2
cd benches/readme-charts && cargo run   # redraws docs/img/*.png from the receipts
```
