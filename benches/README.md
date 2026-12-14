# benches/ - the benchmark harnesses and their receipts

The harnesses that measure this crate live here, and so do the results they produce. Every
performance number quoted in the [README](../README.md#benchmarks) or on the
[benchmarks page](../docs/BENCHMARKS.md) was produced by a program in this directory, in one
named environment, from committed fixtures, and its raw report is committed under `rerun/<date>/`.
A number without such a receipt is not quoted.

## The rerun receipts

`rerun/<date>/` holds one complete re-measurement: the raw JSON report of each program, its log,
the sha256 manifest of the fixtures it read, the test count of the commit measured, the machine
line (container line, cores, memory, CPU model, tool versions) and a `README.md` that states every
command. The latest rerun is what the benchmarks page quotes; an older rerun stays as history.

| Rerun | Commit measured | Incumbents | Programs |
|---|---|---|---|
| [`rerun/2026-12-14/`](rerun/2026-12-14/README.md) | `91cbe0a` (main `cf745fd` plus the harness and documentation) | anydoc 0.2.5 (`6feb6c2`), poppler `pdftotext`, Tesseract | `documents`, `throughput`, `pdf_text` |

## Harnesses

| Path | Measures | Receipts |
|---|---|---|
| [`conversion/`](conversion/README.md) | per-fixture latency against anydoc; throughput at 1 to 64 workers against anydoc; PDF-to-text CER and latency against `pdftotext` and Tesseract run directly | `rerun/<date>/` |
| [`ocr/`](ocr/README.md) | OCR quality, latency and graph fidelity against inference-stack targets (served PaddleOCR-VL, GLM-OCR, candle-native VLMs and the OpenAI-compatible gateways) | none committed yet; a published run is quoted on the benchmarks page only with its report |
| [`marathondocbench/`](marathondocbench/README.md) | hundred-page document parsing (Baidu's MarathonDocBench): page images in, one Markdown file per document out | two of 100 documents measured; the official scorer was not run |
| [`mutants/`](mutants/) | the BibTeX and LaTeX readers against hand-made mutants (30 and 29) | [`mutants/SUMMARY.txt`](mutants/SUMMARY.txt) |
| [`latex-vs-pandoc/`](latex-vs-pandoc/) | structural agreement with pandoc 3.1.3 on 16 LaTeX and 5 BibTeX fixtures | [`latex-vs-pandoc/results.json`](latex-vs-pandoc/results.json) |
| [`pandoc-compat/`](pandoc-compat/README.md) | Markdown output against pandoc's over a generated corpus, with golden files | [`pandoc-compat/results/`](pandoc-compat/results/) and [`DISAGREEMENTS.md`](pandoc-compat/DISAGREEMENTS.md) |
| [`pdf-images/`](pdf-images/) | `pdf::extract_images` listings against poppler's `pdfimages` | [`pdf-images/results-images-mixed.txt`](pdf-images/results-images-mixed.txt) |
| [`docling-contract/`](docling-contract/README.md) | DoclingDocument 1.13.0 conformance of the exporter, against docling-core 2.110.0 | [`docling-contract/conformance-results.json`](docling-contract/conformance-results.json) |
| [`readme-charts/`](readme-charts/) | renders the benchmark charts in `docs/img/` from the tables on the benchmarks page (charton) | the PNGs it writes |
| [`services/`](services/README.md) | sub-services the `ocr/` inference targets need (`candle-serve`) | - |

`ocr/`, `services/candle-serve/` and `conversion/` are their own Cargo workspaces with their own
lockfiles: the first two pin the superdocuments revision they measure, and `conversion` depends
on the crate by path and pins its incumbent. The root [`Cargo.toml`](../Cargo.toml) lists them
under `exclude`.

## History

The `ocr/`, `marathondocbench/` and `services/` directories were imported from the standalone
`superdocuments-bench` repository with their git history preserved (the import is a merge commit
whose second parent is that repository's last `main`), and the benchmark repository itself was
folded into [`webfold`](https://github.com/webfold-ai/webfold) under `bench/`. The conversion
harness in `conversion/` carries the contracts of webfold's `bench/document-h2h`,
`bench/document-throughput` and `bench/ocr-vs-incumbents`, and the September and October 2026
results of those programs are public in webfold's repository under
[`bench/results/`](https://github.com/webfold-ai/webfold/tree/main/bench/results) with their
provenance records.

## License

Apache-2.0. See [LICENSE](LICENSE).
