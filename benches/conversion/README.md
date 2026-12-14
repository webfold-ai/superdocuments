# benches/conversion - conversion benchmarks against anydoc and pdftotext

Three programs measure this crate against public incumbents on public fixtures. Each writes one
JSON report (the rows and the parameters it ran with) and prints a summary; `docs/BENCHMARKS.md`
quotes only numbers whose report is committed under `benches/rerun/<date>/`, together with the
command, the fixtures, the machine and the date.

| Program | Measures | Incumbent |
|---|---|---|
| `documents` | per-fixture hot latency (in process, median of sample means) and cold latency (the runner started fresh) over a document corpus | `anydoc` (Rust crate, MIT) |
| `throughput` | documents per second at 1, 4, 16 and 64 concurrent workers for five configurations, with peak RSS | `anydoc` |
| `pdf_text` | PDF-to-text character error rate (CER) against each fixture's `.expected.txt`, and median wall time per call | poppler's `pdftotext`, and Tesseract run directly |

## Build

```sh
cargo build --release --locked --manifest-path benches/conversion/Cargo.toml
```

This is a standalone workspace (the root `Cargo.toml` excludes it): it depends on `superdocuments`
by path and pins `anydoc` to a revision, so a receipt names the exact code on both sides. Its
lockfile is committed; `--locked` fails if the pins drift. `pdf_text` needs `poppler-utils`
(`pdftotext`, `pdftoppm`) and `tesseract-ocr` with English data on `PATH`.

## Run

```sh
B=benches/conversion/target/release
# 1. Latency: the 45 documents of anydoc's tests/fixtures (one logical core, as the receipt was taken)
taskset -c 1 $B/documents --fixtures <anydoc>/tests/fixtures --out documents.json \
  --manifest documents-fixtures-sha256.txt --warmup 2 --samples 7 --iterations 20
# 2. Throughput over the csv, xlsx and docx fixtures of the same corpus
$B/throughput --fixtures <anydoc>/tests/fixtures --out throughput.json --workers 1,4,16,64 --docs-per-worker 4000 --cache-docs-multiplier 50
# 3. PDF to text on this crate's eight fixtures with ground truth
$B/pdf_text --fixtures tests/fixtures --out pdf-text.json --manifest pdf-text-fixtures-sha256.txt \
  --warmup 1 --samples 5 --iterations 2
```

`<anydoc>` is a checkout of <https://github.com/firecrawl/anydoc> at the revision pinned in
`Cargo.toml`; the manifest files list the sha256 of every fixture used, so a rerun can prove it
measured the same bytes.

## What each contract is

- **Hot latency** converts the same bytes `iterations` times back to back with the output consumed
  by `black_box`, takes the mean, and reports the median of `samples` such means after `warmup`
  calls. The corpus number is the median of the per-fixture medians over the fixtures both tools
  converted. Quality is conversion success only; fidelity is scored by the PDF harness, not here.
- **Throughput** releases N workers at a barrier and divides the documents converted by the wall
  time to the last worker finishing; the two cache configurations convert `--cache-docs-multiplier`
  times as many documents per worker, because 4,000 would finish in milliseconds. `superdocuments_fold_*` build the cache inside the worker (the
  first lift is timed) and compute identities once per fixture before the timed region.
- **CER** is the alphanumeric-lowercase Levenshtein distance over the reference length, page
  markers dropped, `null` when either side is empty. `pdftotext` runs with `-layout -nopgbrk`;
  `tesseract_direct` rasterises at 200 dpi and recognises each page with `--psm 3`; the shipped
  route is `pdf::extract_file_with_ocr_options` with default options. Subprocess timings include
  process start-up.

Numbers move with the machine: the ratio between the two tools is the claim that carries; an
absolute time or rate is read against the machine line in its receipt.
