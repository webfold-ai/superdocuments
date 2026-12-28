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

