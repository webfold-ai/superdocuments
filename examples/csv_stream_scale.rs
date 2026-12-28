//! Reproducible synthetic CSV scaling: no datasets persisted or downloaded.
//! cargo run --release --example csv_stream_scale -- stream 1000000
//! cargo run --release --example csv_stream_scale -- legacy 100000
//! cargo run --release --example csv_stream_scale -- slice 100000
use sha2::{Digest, Sha256};
use std::io::{BufReader, Read, Write};
use std::time::Instant;
use superdocuments::{
    csv_stream::{CsvLimits, CsvRowStream},
    document,
};

const ROW: &[u8] = "id,\"한字,quoted\",42\r\n".as_bytes();

struct RepeatRows {
    remaining: u64,
    offset: usize,
}
impl Read for RepeatRows {
    fn read(&mut self, mut out: &mut [u8]) -> std::io::Result<usize> {
        let total = out.len();
        while !out.is_empty() && self.remaining != 0 {
            let n = (ROW.len() - self.offset).min(out.len());
            out[..n].copy_from_slice(&ROW[self.offset..self.offset + n]);
            out = &mut out[n..];
            self.offset += n;
            if self.offset == ROW.len() {
                self.remaining -= 1;
                self.offset = 0;
            }
        }
        Ok(total - out.len())
    }
}
#[derive(Default)]
struct HashSink {
    digest: Sha256,
    bytes: u64,
}
impl Write for HashSink {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.bytes = self
            .bytes
            .checked_add(data.len() as u64)
            .ok_or(std::io::Error::other("size overflow"))?;
        self.digest.update(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args
        .get(1)
        .map(String::as_str)
        .ok_or("mode: stream|legacy|slice")?;
    let count: u64 = args.get(2).ok_or("row count")?.parse()?;
    let ceiling = if mode == "stream" {
        20_000_000
    } else {
        1_000_000
    };
    if count > ceiling {
        return Err("synthetic benchmark row count exceeds mode quota".into());
    }
    let source_bytes = count
        .checked_mul(ROW.len() as u64)
        .ok_or("input bytes overflow")?;
    let mut expected = Sha256::new();
    for _ in 0..count {
        expected.update(ROW);
    }
    let expected: [u8; 32] = expected.finalize().into();
    if mode == "stream" {
        let limits = CsvLimits {
            max_input_bytes: source_bytes,
            max_rows: count,
            max_cells: count.checked_mul(3).ok_or("cells overflow")?,
            max_row_bytes: 128,
            max_cell_bytes: 64,
            max_columns: 3,
        };
        let start = Instant::now();
        let mut reader = CsvRowStream::new(
            BufReader::with_capacity(
                64 * 1024,
                RepeatRows {
                    remaining: count,
                    offset: 0,
                },
            ),
            b',',
            limits,
        )?;
        let mut verified = 0u64;
        while let Some(row) = reader.next_row()? {
            if row.index != verified
                || row.cells.len() != 3
                || row.cells[1].text != "한字,quoted"
                || row.raw.start != verified * ROW.len() as u64
                || row.raw.end != (verified + 1) * ROW.len() as u64
            {
                return Err("source coordinate/value mismatch".into());
            }
            verified += 1;
        }
        let elapsed = start.elapsed();
        let receipt = reader.complete_receipt().ok_or("missing EOF receipt")?;
        if receipt.sha256 != expected
            || receipt.rows != count
            || receipt.cells != count * 3
            || verified != count
        {
            return Err("receipt mismatch".into());
        }
        println!(
            "mode={mode} rows={count} bytes={source_bytes} output=rows sha256={} ms={:.3}",
            hex(&receipt.sha256),
            elapsed.as_secs_f64() * 1e3
        );
    } else if mode == "legacy" || mode == "slice" {
        let mut input = Vec::with_capacity(usize::try_from(source_bytes)?);
        for _ in 0..count {
            input.extend_from_slice(ROW);
        }
        let start = Instant::now();
        let mut sink = HashSink::default();
        if mode == "legacy" {
            let rendered = document::convert_bytes("csv", &input).map_err(std::io::Error::other)?;
            sink.write_all(rendered.as_bytes())?;
        } else {
            document::convert_streaming("csv", &input, &mut sink).map_err(std::io::Error::other)?;
        }
        let elapsed = start.elapsed();
        println!(
            "mode={mode} rows={count} bytes={source_bytes} output_bytes={} sha256={} ms={:.3}",
            sink.bytes,
            hex(&sink.digest.finalize()),
            elapsed.as_secs_f64() * 1e3
        );
    } else {
        return Err("mode: stream|legacy|slice".into());
    }
    // Linux process peak (includes runtime, generated input, and output buffers).
    // On other systems use the platform's equivalent RSS measurement.
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            println!("{}", line);
        }
    }
    Ok(())
}
