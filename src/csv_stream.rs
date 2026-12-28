//! Bounded sequential CSV ingestion with exact physical source ranges.
//!
//! One row is resident, not the dataset. A complete source receipt is available
//! only after the final EOF call; returned rows before that are provisional.
//! A durable importer must stage/commit against that receipt, or discard all
//! provisional rows on error. This module does not publish to a store.
use sha2::{Digest, Sha256};
use std::io::BufRead;
use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub struct CsvLimits {
    pub max_input_bytes: u64,
    pub max_rows: u64,
    pub max_cells: u64,
    /// Includes raw delimiters, quotes, and row terminator.
    pub max_row_bytes: u64,
    pub max_cell_bytes: usize,
    pub max_columns: u32,
}

impl Default for CsvLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 256 * 1024 * 1024,
            max_rows: 10_000_000,
            max_cells: 20_000_000,
            max_row_bytes: 16 * 1024 * 1024,
            max_cell_bytes: 4 * 1024 * 1024,
            max_columns: 65_536,
        }
    }
}

impl CsvLimits {
    /// Preserve the existing immutable slice converter's size envelope.
    /// A real external stream should use caller-chosen explicit quotas.
    pub(crate) fn for_slice(len: usize) -> Self {
        let bytes = u64::try_from(len).unwrap_or(u64::MAX);
        Self {
            max_input_bytes: bytes,
            max_rows: bytes.saturating_add(1),
            max_cells: bytes.saturating_add(1),
            max_row_bytes: bytes,
            max_cell_bytes: len,
            max_columns: u32::MAX,
        }
    }
}

#[derive(Debug)]
pub enum CsvError {
    Io(std::io::Error),
    UnsupportedEncoding,
    UnsupportedDelimiter,
    InvalidUtf8,
    UnterminatedQuote,
    Limit(&'static str),
    Overflow,
    Failed,
}

impl std::fmt::Display for CsvError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "CSV input: {e}"),
            Self::UnsupportedEncoding => f.write_str("CSV stream requires UTF-8, not UTF-16"),
            Self::UnsupportedDelimiter => {
                f.write_str("CSV delimiter must be comma, semicolon, or tab")
            }
            Self::InvalidUtf8 => f.write_str("invalid UTF-8 CSV cell"),
            Self::UnterminatedQuote => f.write_str("unterminated CSV quote"),
            Self::Limit(s) => write!(f, "CSV quota exceeded: {s}"),
            Self::Overflow => f.write_str("CSV coordinate overflow"),
            Self::Failed => f.write_str("CSV stream previously failed; no complete receipt"),
        }
    }
}

impl std::error::Error for CsvError {}

#[derive(Debug, PartialEq, Eq)]
pub struct CsvCell {
    pub column: u32,
    /// Half-open byte offsets of the raw source field (quotes included).
    /// Delimiters and a CRLF/LF row terminator are excluded.
    pub raw: Range<u64>,
    pub text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CsvRow {
    pub index: u64,
    /// Half-open byte offsets of the raw source row, including terminator.
    /// A leading UTF-8 BOM is excluded from the first row but included in the receipt hash.
    pub raw: Range<u64>,
    pub cells: Vec<CsvCell>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CsvReceipt {
    pub sha256: [u8; 32],
    pub bytes: u64,
    pub rows: u64,
    pub cells: u64,
}

pub struct CsvRowStream<R> {
    reader: R,
    delimiter: u8,
    limits: CsvLimits,
    prefix: [u8; 3],
    prefix_len: usize,
    prefix_pos: usize,
    offset: u64,
    rows: u64,
    cells: u64,
    digest: Sha256,
    hash_buf: [u8; 4096],
    hash_len: usize,
    receipt: Option<CsvReceipt>,
    failed: bool,
    utf8_remaining: u8,
    utf8_low: u8,
    utf8_high: u8,
}

impl<R: BufRead> CsvRowStream<R> {
    /// Explicit delimiter; no read-ahead of the complete first logical row.
    /// UTF-8 with or without BOM; UTF-16 is refused here. The separate legacy
    /// immutable converter retains its UTF-16 path.
    pub fn new(mut reader: R, delimiter: u8, limits: CsvLimits) -> Result<Self, CsvError> {
        if !matches!(delimiter, b',' | b';' | b'\t') {
            return Err(CsvError::UnsupportedDelimiter);
        }
        let mut prefix = [0; 3];
        let mut prefix_len = 0;
        while prefix_len < prefix.len() {
            let buf = reader.fill_buf().map_err(CsvError::Io)?;
            if buf.is_empty() {
                break;
            }
            let n = (prefix.len() - prefix_len).min(buf.len());
            prefix[prefix_len..prefix_len + n].copy_from_slice(&buf[..n]);
            reader.consume(n);
            prefix_len += n;
        }
        if prefix[..prefix_len].starts_with(&[0xff, 0xfe])
            || prefix[..prefix_len].starts_with(&[0xfe, 0xff])
        {
            return Err(CsvError::UnsupportedEncoding);
        }
        let bom = prefix_len == 3 && prefix == [0xef, 0xbb, 0xbf];
        if bom && limits.max_input_bytes < 3 {
            return Err(CsvError::Limit("input bytes"));
        }
        let mut digest = Sha256::new();
        if bom {
            digest.update(prefix);
        }
        Ok(Self {
            reader,
            delimiter,
            limits,
            prefix,
            prefix_len,
            prefix_pos: if bom { 3 } else { 0 },
            offset: if bom { 3 } else { 0 },
            rows: 0,
            cells: 0,
            digest,
            hash_buf: [0; 4096],
            hash_len: 0,
            receipt: None,
            failed: false,
            utf8_remaining: 0,
            utf8_low: 0x80,
            utf8_high: 0xbf,
        })
    }

    /// Call until `Ok(None)`. A row is provisional until EOF and receipt.
    pub fn next_row(&mut self) -> Result<Option<CsvRow>, CsvError> {
        if self.failed {
            return Err(CsvError::Failed);
        }
        if self.receipt.is_some() {
            return Ok(None);
        }
        let result = self.read_row();
        if result.is_err() {
            self.failed = true;
        } else if matches!(result, Ok(None)) {
            self.digest.update(&self.hash_buf[..self.hash_len]);
            let digest = std::mem::take(&mut self.digest).finalize();
            self.receipt = Some(CsvReceipt {
                sha256: digest.into(),
                bytes: self.offset,
                rows: self.rows,
                cells: self.cells,
            });
        }
        result
    }

    pub fn complete_receipt(&self) -> Option<&CsvReceipt> {
        self.receipt.as_ref()
    }

    fn peek(&mut self) -> Result<Option<u8>, CsvError> {
        if self.prefix_pos < self.prefix_len {
            Ok(Some(self.prefix[self.prefix_pos]))
        } else {
            Ok(self
                .reader
                .fill_buf()
                .map_err(CsvError::Io)?
                .first()
                .copied())
        }
    }

    fn take(&mut self) -> Result<Option<u8>, CsvError> {
        let Some(b) = self.peek()? else {
            if self.utf8_remaining != 0 {
                return Err(CsvError::InvalidUtf8);
            }
            return Ok(None);
        };
        if self.offset >= self.limits.max_input_bytes {
            return Err(CsvError::Limit("input bytes"));
        }
        self.validate_utf8_byte(b)?;
        if self.prefix_pos < self.prefix_len {
            self.prefix_pos += 1;
        } else {
            self.reader.consume(1);
        }
        self.offset = self.offset.checked_add(1).ok_or(CsvError::Overflow)?;
        self.hash_buf[self.hash_len] = b;
        self.hash_len += 1;
        if self.hash_len == self.hash_buf.len() {
            self.digest.update(&self.hash_buf);
            self.hash_len = 0;
        }
        Ok(Some(b))
    }

    // Strict raw UTF-8, before CSV quote removal. A codepoint cannot be
    // assembled from invalid byte sequences separated by ASCII syntax.
    fn validate_utf8_byte(&mut self, b: u8) -> Result<(), CsvError> {
        if self.utf8_remaining != 0 {
            if b < self.utf8_low || b > self.utf8_high {
                return Err(CsvError::InvalidUtf8);
            }
            self.utf8_remaining -= 1;
            self.utf8_low = 0x80;
            self.utf8_high = 0xbf;
            return Ok(());
        }
        let (remaining, low, high) = match b {
            0x00..=0x7f => (0, 0x80, 0xbf),
            0xc2..=0xdf => (1, 0x80, 0xbf),
            0xe0 => (2, 0xa0, 0xbf),
            0xe1..=0xec | 0xee..=0xef => (2, 0x80, 0xbf),
            0xed => (2, 0x80, 0x9f),
            0xf0 => (3, 0x90, 0xbf),
            0xf1..=0xf3 => (3, 0x80, 0xbf),
            0xf4 => (3, 0x80, 0x8f),
            _ => return Err(CsvError::InvalidUtf8),
        };
        self.utf8_remaining = remaining;
        self.utf8_low = low;
        self.utf8_high = high;
        Ok(())
    }

    fn check_row_bytes(&self, start: u64) -> Result<(), CsvError> {
        if self.offset - start > self.limits.max_row_bytes {
            Err(CsvError::Limit("row bytes"))
        } else {
            Ok(())
        }
    }

    fn push_byte(&self, cell: &mut Vec<u8>, byte: u8) -> Result<(), CsvError> {
        if cell.len() >= self.limits.max_cell_bytes {
            return Err(CsvError::Limit("cell bytes"));
        }
        cell.push(byte);
        Ok(())
    }

    fn finish_cell(
        &self,
        cells: &mut Vec<CsvCell>,
        cell: &mut Vec<u8>,
        raw: Range<u64>,
    ) -> Result<(), CsvError> {
        let column = u32::try_from(cells.len()).map_err(|_| CsvError::Overflow)?;
        if column >= self.limits.max_columns {
            return Err(CsvError::Limit("columns"));
        }
        let next_total = self
            .cells
            .checked_add(u64::from(column) + 1)
            .ok_or(CsvError::Overflow)?;
        if next_total > self.limits.max_cells {
            return Err(CsvError::Limit("cells"));
        }
        let text = String::from_utf8(std::mem::take(cell)).map_err(|_| CsvError::InvalidUtf8)?;
        cells.push(CsvCell { column, raw, text });
        Ok(())
    }

    fn finish_row(&mut self, start: u64, cells: Vec<CsvCell>) -> Result<Option<CsvRow>, CsvError> {
        if self.rows >= self.limits.max_rows {
            return Err(CsvError::Limit("rows"));
        }
        let count = u64::try_from(cells.len()).map_err(|_| CsvError::Overflow)?;
        let new_count = self.cells.checked_add(count).ok_or(CsvError::Overflow)?;
        if new_count > self.limits.max_cells {
            return Err(CsvError::Limit("cells"));
        }
        let index = self.rows;
        self.rows = self.rows.checked_add(1).ok_or(CsvError::Overflow)?;
        self.cells = new_count;
        Ok(Some(CsvRow {
            index,
            raw: start..self.offset,
            cells,
        }))
    }

    fn read_row(&mut self) -> Result<Option<CsvRow>, CsvError> {
        let start = self.offset;
        let mut cell_start = start;
        let mut cells = Vec::new();
        let mut cell = Vec::new();
        let mut quoted = false;
        let mut cr_before_lf = None;
        while let Some(b) = self.take()? {
            let before = self.offset - 1;
            self.check_row_bytes(start)?;
            match b {
                b'"' if quoted && self.peek()? == Some(b'"') => {
                    let _ = self.take()?;
                    self.check_row_bytes(start)?;
                    self.push_byte(&mut cell, b'"')?;
                }
                b'"' => quoted = !quoted,
                b if b == self.delimiter && !quoted => {
                    self.finish_cell(&mut cells, &mut cell, cell_start..before)?;
                    cell_start = self.offset;
                }
                b'\n' if !quoted => {
                    self.finish_cell(
                        &mut cells,
                        &mut cell,
                        cell_start..cr_before_lf.unwrap_or(before),
                    )?;
                    return self.finish_row(start, cells);
                }
                b'\r' if !quoted && self.peek()? == Some(b'\n') => {
                    cr_before_lf = Some(before);
                }
                _ => self.push_byte(&mut cell, b)?,
            }
        }
        if quoted {
            return Err(CsvError::UnterminatedQuote);
        }
        // Preserve existing CSV parsing of final empty cells and quote-only rows.
        if !cells.is_empty() || !cell.is_empty() {
            self.finish_cell(&mut cells, &mut cell, cell_start..self.offset)?;
            self.finish_row(start, cells)
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor, Read};
    fn collect(input: &[u8], delimiter: u8, buffer: usize) -> (Vec<CsvRow>, CsvReceipt) {
        let mut stream = CsvRowStream::new(
            BufReader::with_capacity(buffer, Cursor::new(input)),
            delimiter,
            CsvLimits::for_slice(input.len()),
        )
        .unwrap();
        let mut rows = Vec::new();
        while let Some(row) = stream.next_row().unwrap() {
            assert!(stream.complete_receipt().is_none());
            rows.push(row);
        }
        let receipt = stream.complete_receipt().unwrap().clone();
        assert_eq!(receipt.sha256, <[u8; 32]>::from(Sha256::digest(input)));
        assert_eq!(receipt.bytes, input.len() as u64);
        assert_eq!(receipt.rows, rows.len() as u64);
        (rows, receipt)
    }
    #[test]
    fn exact_raw_ranges_cross_buffers_bom_crlf_and_multilingual() {
        let text = "\u{feff}name,内容\r\n\"한,字\",\"a\"\"b\r\nç\"\nshort\n";
        let data = text.as_bytes();
        let (rows, receipt) = collect(data, b',', 1);
        for size in 2..32 {
            assert_eq!(
                collect(data, b',', size),
                (rows.clone_for_test(), receipt.clone())
            );
        }
        assert_eq!(rows.len(), 3);
        assert_eq!(
            &data[rows[0].raw.start as usize..rows[0].raw.end as usize],
            "name,内容\r\n".as_bytes()
        );
        assert_eq!(rows[1].cells[0].text, "한,字");
        assert_eq!(rows[1].cells[1].text, "a\"b\r\nç");
        assert_eq!(
            &data[rows[1].cells[1].raw.start as usize..rows[1].cells[1].raw.end as usize],
            "\"a\"\"b\r\nç\"".as_bytes()
        );
        assert_eq!(rows[2].cells.len(), 1);
    }
    // Test-only copy to compare tiny-buffer executions without a production Clone API.
    trait CloneRows {
        fn clone_for_test(&self) -> Vec<CsvRow>;
    }
    impl CloneRows for Vec<CsvRow> {
        fn clone_for_test(&self) -> Vec<CsvRow> {
            self.iter()
                .map(|r| CsvRow {
                    index: r.index,
                    raw: r.raw.clone(),
                    cells: r
                        .cells
                        .iter()
                        .map(|c| CsvCell {
                            column: c.column,
                            raw: c.raw.clone(),
                            text: c.text.clone(),
                        })
                        .collect(),
                })
                .collect()
        }
    }
    #[test]
    fn empty_final_trailing_and_delimiter_parity() {
        let cases: &[(&[u8], u8, &[&[&str]])] = &[
            (b"", b',', &[]),
            (b"\"\"", b',', &[]),
            (b"\n", b',', &[&[""]]),
            (b",", b',', &[&["", ""]]),
            (b"h\n", b',', &[&["h"]]),
            (b"h", b',', &[&["h"]]),
            (b"h\r", b',', &[&["h\r"]]),
            (b"h\r\n", b',', &[&["h"]]),
            (b"a;b\n1", b';', &[&["a", "b"], &["1"]]),
            (b"a\tb\n\tx", b'\t', &[&["a", "b"], &["", "x"]]),
        ];
        for (bytes, d, expect) in cases {
            let (rows, _) = collect(bytes, *d, 1);
            let actual: Vec<Vec<&str>> = rows
                .iter()
                .map(|row| row.cells.iter().map(|c| c.text.as_str()).collect())
                .collect();
            assert_eq!(&actual, expect);
        }
    }
    #[test]
    fn changed_source_receipt_differs_even_at_equal_length() {
        let (_, a) = collect(b"x,y\n", b',', 1);
        let (_, b) = collect(b"x,z\n", b',', 2);
        assert_eq!(a.bytes, b.bytes);
        assert_eq!(a.rows, b.rows);
        assert_ne!(a.sha256, b.sha256);
    }
    #[test]
    fn invalid_raw_utf8_truncation_and_utf16_never_complete() {
        for bytes in [
            b"ok\n\"bad".as_slice(),
            b"ok\n\xff".as_slice(),
            b"ok\n\xe2\"\x82\xac".as_slice(),
            b"ok\n\xf0\x9f".as_slice(),
            b"ok\n\xed\xa0\x80".as_slice(),
        ] {
            let mut stream =
                CsvRowStream::new(Cursor::new(bytes), b',', CsvLimits::default()).unwrap();
            assert!(stream.next_row().unwrap().is_some());
            assert!(stream.next_row().is_err());
            assert!(stream.complete_receipt().is_none());
            assert!(matches!(stream.next_row(), Err(CsvError::Failed)));
        }
        assert!(matches!(
            CsvRowStream::new(
                Cursor::new([0xff, 0xfe, b'a', 0]),
                b',',
                CsvLimits::default()
            ),
            Err(CsvError::UnsupportedEncoding)
        ));
    }
    #[test]
    fn each_quota_refuses_without_complete_receipt() {
        let data = b"a,b\nlong,value\n";
        let base = CsvLimits::default();
        for limits in [
            CsvLimits {
                max_input_bytes: 5,
                ..base
            },
            CsvLimits {
                max_rows: 1,
                ..base
            },
            CsvLimits {
                max_cells: 3,
                ..base
            },
            CsvLimits {
                max_row_bytes: 5,
                ..base
            },
            CsvLimits {
                max_cell_bytes: 2,
                ..base
            },
            CsvLimits {
                max_columns: 1,
                ..base
            },
        ] {
            let mut stream = CsvRowStream::new(Cursor::new(data), b',', limits).unwrap();
            loop {
                match stream.next_row() {
                    Ok(Some(_)) => {}
                    Ok(None) => panic!("quota silently accepted"),
                    Err(CsvError::Limit(_)) => break,
                    Err(e) => panic!("{e}"),
                }
            }
            assert!(stream.complete_receipt().is_none());
        }
    }
    #[test]
    fn offsets_and_counters_not_narrow_and_checked_overflow() {
        let data = b"q,r\n";
        let mut stream = CsvRowStream::new(
            Cursor::new(data),
            b',',
            CsvLimits {
                max_input_bytes: u64::MAX,
                max_rows: u64::MAX,
                max_cells: u64::MAX,
                ..CsvLimits::default()
            },
        )
        .unwrap();
        // Set a synthetic already-consumed boundary to exercise widths without allocating GB.
        stream.offset = u64::from(u32::MAX) + 10;
        stream.rows = u64::from(u32::MAX) + 1;
        let row = stream.next_row().unwrap().unwrap();
        assert_eq!(row.index, u64::from(u32::MAX) + 1);
        assert_eq!(row.raw.start, u64::from(u32::MAX) + 10);
        // Counter overflow cannot become a complete receipt.
        let mut overflow = CsvRowStream::new(
            Cursor::new(data),
            b',',
            CsvLimits {
                max_input_bytes: u64::MAX,
                max_rows: u64::MAX,
                max_cells: u64::MAX,
                ..CsvLimits::default()
            },
        )
        .unwrap();
        overflow.cells = u64::MAX;
        assert!(matches!(overflow.next_row(), Err(CsvError::Overflow)));
        assert!(overflow.complete_receipt().is_none());
        // Width beyond the old u16 cache cannot wrap in streaming coordinates.
        let wide: Vec<u8> = std::iter::repeat_n(b',', u16::MAX as usize)
            .chain([b'\n'])
            .collect();
        let mut stream = CsvRowStream::new(Cursor::new(wide), b',', CsvLimits::default()).unwrap();
        let row = stream.next_row().unwrap().unwrap();
        assert_eq!(row.cells.len(), 65536);
        assert_eq!(row.cells.last().unwrap().column, 65535);
        assert!(stream.next_row().unwrap().is_none());
    }
    #[test]
    fn io_failure_after_row_prevents_commit_receipt() {
        struct Failing {
            remaining: &'static [u8],
        }
        impl Read for Failing {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                if self.remaining.is_empty() {
                    return Err(std::io::Error::other("synthetic source failure"));
                }
                let n = out.len().min(self.remaining.len());
                out[..n].copy_from_slice(&self.remaining[..n]);
                self.remaining = &self.remaining[n..];
                Ok(n)
            }
        }
        let mut stream = CsvRowStream::new(
            BufReader::with_capacity(
                1,
                Failing {
                    remaining: b"a,b\n",
                },
            ),
            b',',
            CsvLimits::default(),
        )
        .unwrap();
        assert!(stream.next_row().unwrap().is_some());
        assert!(stream.next_row().is_err());
        assert!(stream.complete_receipt().is_none());
    }
}
