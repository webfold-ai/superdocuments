# Bounded CSV ingestion

`csv_stream::CsvRowStream<R: BufRead>` is a sequential UTF-8 CSV reader for datasets whose bytes need not fit in memory. Supply the delimiter explicitly (comma, semicolon or tab), a bounded buffer and quotas for input bytes, rows, total physical cells, raw row bytes, decoded cell bytes and columns. A leading UTF-8 BOM is accepted; UTF-16 is refused by this reader. It preserves the existing CSV parser's quote/delimiter/newline semantics.

```rust,no_run
use std::{fs::File, io::BufReader};
use superdocuments::csv_stream::{CsvLimits, CsvRowStream};

fn read_dataset(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let reader = BufReader::with_capacity(64 * 1024, File::open(path)?);
    let mut rows = CsvRowStream::new(reader, b',', CsvLimits::default())?;
    while let Some(row) = rows.next_row()? {
        // Stage one row, with its original byte ranges; do not publish yet.
        // The caller can use a durable staging store rather than retaining rows.
        assert!(rows.complete_receipt().is_none());
        drop(row);
    }
    let receipt = rows.complete_receipt().ok_or("incomplete CSV")?;
    // The complete SHA-256, byte length, row and cell counts now identify
    // the source. Actual transactional commit is the caller's responsibility.
    println!("{} rows", receipt.rows);
    Ok(())
}
```

Rows use checked u64 indexes and half-open physical byte ranges. Raw cell ranges include source quotes, exclude delimiters and CRLF/LF terminators; decoded cell text remains separate. Row ranges include their terminators. The source hash covers every byte, including a UTF-8 BOM. Receipt is available only after `Ok(None)`; every malformed, quota, source I/O or encoding failure leaves no complete receipt. The reader does not itself guarantee durability, transaction isolation, remote retry, or arbitrary offset resumption. Stage under source identity and restart from the original input on refusal until a higher-level transactional resume contract is mounted.

For the existing immutable byte-slice APIs, UTF-8 `document::convert_streaming("csv", data, out)` now validates and discovers global column width in a first pass; the second writes one padded Markdown row at a time without retaining the whole row collection or output. It checks exact source receipts across passes. Because Markdown padding can expand a ragged table, callers requiring output quotas must provide a bounded `Write` sink; any write error leaves provisional output. UTF-16 retains explicit legacy decoding within the 256 MiB legacy streaming-input quota; other formats still use their existing materializing paths.

The existing Apeiron-backed CSV cache now preserves empty cells, all-empty rows, ragged width and final newline, refusing u16 width / u32 coordinate overflow before successful lift. To avoid short-key identity confusion when data is untrusted or content-addressed, `DocumentCache::convert_verified` checks the supplied full SHA-256 before cache lookup, stores both halves in exact Apeiron coordinates, and keeps these keys separate from the historical caller-supplied u64 optimization. The old method still requires trusted identity within caller scope; neither cache is a tenant authorization boundary.

Run the synthetic scale example without downloading a dataset:

```sh
cargo run --release --locked --example csv_stream_scale -- stream 1000000
cargo run --release --locked --example csv_stream_scale -- legacy 100000
cargo run --release --locked --example csv_stream_scale -- slice 100000
```

The `stream` arm is one sequential source read including SHA-256, exact row provenance checks, and no Markdown serialization. The `legacy` and `slice` arms both generate an immutable byte slice, produce identical Markdown and hash output. Separate these boundaries when comparing throughput; CSV support is not proof of unbounded PDF, archive, workbook, or OCR ingestion. Existing format/service safety limits remain in force.


## Executed scaling evidence

The exact locked library suite passed 558 tests on the implementation, including the 4,096 deterministic legacy/stream parser parity cases (512 sampled cache comparisons), raw-byte provenance, malformed UTF-8/quotes, widths, all quotas and verified source conflict refusal. Existing PDF/OCR and archive tests were included. The full-crate optimized example build was stopped to avoid exhausting a shared executor's temporary disk. The small `benches/csv-stream-scaling` Rust harness instead compiles the actual owning `csv_stream.rs` and the exact CSV parser/renderer functions extracted at build time from `document.rs`, with only the CSV dispatch wrapper. It uses the same locked SHA-256 dependency. This is a kernel/renderer benchmark, not a whole-service optimized release benchmark.

Reproduce that bounded build:

```sh
cargo run --manifest-path benches/csv-stream-scaling/Cargo.toml --release --locked --example csv_stream_scale -- stream 20000000
cargo run --manifest-path benches/csv-stream-scaling/Cargo.toml --release --locked --example csv_stream_scale -- legacy 1000000
cargo run --manifest-path benches/csv-stream-scaling/Cargo.toml --release --locked --example csv_stream_scale -- slice 1000000
```

Three runs per arm/size, medians shown; Linux process VmHWM (peak KiB), shared executor, elapsed excludes synthetic generator preparation. The row-stream arm includes reading, parsing, hashing and verifying exact row indexes, raw ranges and values; it produces no Markdown. Equivalent Markdown arms include renderer and output SHA-256; legacy materializes output and row collection, slice renders to a hash sink from an already resident immutable input.

| Rows | Input bytes | Row stream ms / peak KiB | Legacy Markdown ms / peak KiB | Two-pass Markdown ms / peak KiB |
|---:|---:|---:|---:|---:|
| 1,000 | 23,000 | 0.289 / 1,236 | 0.244 / 1,348 | 0.403 / 1,204 |
| 100,000 | 2,300,000 | 21.995 / 1,236 | 31.227 / 31,004 | 44.987 / 3,252 |
| 1,000,000 | 23,000,000 | 236.689 / 1,236 | 517.103 / 299,916 | 491.144 / 23,468 |
| 20,000,000 (virtual stream only) | 460,000,000 | 6,024.833 / 1,232 | not run | not run |

All source hashes and equivalent Markdown output hashes matched across repeats and across exact renderer arms. One million-row Markdown memory dropped 12.78×; 100,000-row memory dropped 9.53×. The two-pass renderer is slower at 100,000 rows; the noisy million-row sample does **not** establish a speed improvement. The one-pass reader reached about 4.23 million rows/s at one million rows and 3.32 million rows/s at 20 million, with bounded resident memory. The 20-million-row test uses explicit caller quotas (460 MB input and 60 million physical cells), not a disabled limit, and creates no persisted dataset. All measured input rows have three fields. Wider/ragged inputs are covered by correctness tests, not these throughput measurements.

Raw synthetic measurements are in `benches/csv-stream-scaling/measurements.tsv`. Full-format release benchmark remains unqualified; this is not evidence of arbitrary-sized PDFs, scanned-page OCR, cross-tenant persistence, or durable resumable import.

