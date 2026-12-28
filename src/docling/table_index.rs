//! Borrowed table topology: half-open spans, exact owners, no invented geometry.
//! The index is local to the immutable TableData it borrows.
use super::types::TableData;
use serde_json::Value;
use std::fmt;

const LIMIT: usize = 1_048_576;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableIndexError {
    InvalidExtent,
    InvalidCell(usize),
    Overlap(usize),
    TooLarge,
}
impl fmt::Display for TableIndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidExtent => write!(f, "invalid table extent"),
            Self::InvalidCell(i) => write!(f, "invalid table cell {i}"),
            Self::Overlap(i) => write!(f, "overlapping table cell {i}"),
            Self::TooLarge => write!(f, "table topology exceeds rendering limit"),
        }
    }
}
impl std::error::Error for TableIndexError {}
#[derive(Clone, Copy, Debug)]
pub struct Cell<'a> {
    pub row: usize,
    pub col: usize,
    pub end_row: usize,
    pub end_col: usize,
    raw: &'a Value,
}
impl<'a> Cell<'a> {
    pub fn raw(self) -> &'a Value {
        self.raw
    }
    pub fn text(self) -> &'a str {
        self.raw["text"].as_str().expect("validated")
    }
}
#[derive(Clone, Copy)]
struct Interval {
    start: usize,
    end: usize,
    owner: usize,
}
enum Storage {
    Dense(Vec<usize>),
    Rows(Vec<Vec<Interval>>),
}
/// Validated logical topology. Owner IDs are ordinal within this borrowed source,
/// not globally persistent cell identities. Missing slots differ from empty cells.
pub struct TableIndex<'a> {
    rows: usize,
    cols: usize,
    cells: Vec<Cell<'a>>,
    storage: Storage,
}
impl<'a> TableIndex<'a> {
    pub fn new(data: &'a TableData) -> Result<Self, TableIndexError> {
        let mut cells = Vec::new();
        let (mut inferred_rows, mut inferred_cols, mut intervals) = (0usize, 0usize, 0usize);
        let extent = |v: Option<i64>| {
            v.map(|n| usize::try_from(n).map_err(|_| TableIndexError::InvalidExtent))
                .transpose()
        };
        let row_declared = extent(data.num_rows)?;
        let col_declared = extent(data.num_cols)?;
        for (i, raw) in data.table_cells.iter().flatten().enumerate() {
            let invalid = TableIndexError::InvalidCell(i);
            let field = |key| {
                raw.get(key)
                    .and_then(Value::as_i64)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or(invalid)
            };
            let (row, col, end_row, end_col) = (
                field("start_row_offset_idx")?,
                field("start_col_offset_idx")?,
                field("end_row_offset_idx")?,
                field("end_col_offset_idx")?,
            );
            if row >= end_row || col >= end_col || raw.get("text").and_then(Value::as_str).is_none()
            {
                return Err(invalid);
            }
            for (key, span) in [("row_span", end_row - row), ("col_span", end_col - col)] {
                if let Some(v) = raw.get(key) {
                    if !v.is_null()
                        && v.as_u64().and_then(|n| usize::try_from(n).ok()) != Some(span)
                    {
                        return Err(invalid);
                    }
                }
            }
            inferred_rows = inferred_rows.max(end_row);
            inferred_cols = inferred_cols.max(end_col);
            intervals = intervals
                .checked_add(end_row - row)
                .ok_or(TableIndexError::TooLarge)?;
            if cells.len() >= LIMIT || intervals > LIMIT {
                return Err(TableIndexError::TooLarge);
            }
            cells.push(Cell {
                row,
                col,
                end_row,
                end_col,
                raw,
            });
        }
        let rows = row_declared.unwrap_or(inferred_rows);
        let cols = col_declared.unwrap_or(inferred_cols);
        if inferred_rows > rows || inferred_cols > cols {
            return Err(TableIndexError::InvalidExtent);
        }
        let slots = rows.checked_mul(cols).ok_or(TableIndexError::TooLarge)?;
        if rows > LIMIT || cols > LIMIT || slots > LIMIT {
            return Err(TableIndexError::TooLarge);
        }
        // Logical byte-cost estimate, independent of benchmark labels.
        let dense_bytes = slots.saturating_mul(std::mem::size_of::<usize>());
        let interval_bytes = rows
            .saturating_mul(std::mem::size_of::<Vec<Interval>>())
            .saturating_add(intervals.saturating_mul(std::mem::size_of::<Interval>()));
        let storage = if dense_bytes <= interval_bytes {
            let mut owner = vec![usize::MAX; slots];
            for (i, c) in cells.iter().enumerate() {
                for r in c.row..c.end_row {
                    for col in c.col..c.end_col {
                        let p = r * cols + col;
                        if owner[p] != usize::MAX {
                            return Err(TableIndexError::Overlap(i));
                        }
                        owner[p] = i;
                    }
                }
            }
            Storage::Dense(owner)
        } else {
            let mut row_index = vec![Vec::new(); rows];
            for (i, c) in cells.iter().enumerate() {
                for slots in &mut row_index[c.row..c.end_row] {
                    slots.push(Interval {
                        start: c.col,
                        end: c.end_col,
                        owner: i,
                    });
                }
            }
            for slots in &mut row_index {
                slots.sort_unstable_by_key(|s| s.start);
                for pair in slots.windows(2) {
                    if pair[0].end > pair[1].start {
                        return Err(TableIndexError::Overlap(pair[1].owner));
                    }
                }
            }
            Storage::Rows(row_index)
        };
        Ok(Self {
            rows,
            cols,
            cells,
            storage,
        })
    }
    pub fn dimensions(&self) -> (usize, usize) {
        (self.rows, self.cols)
    }
    pub fn cells(&self) -> &[Cell<'a>] {
        &self.cells
    }
    pub fn owner(&self, row: usize, col: usize) -> Option<usize> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        match &self.storage {
            Storage::Dense(v) => {
                let i = v[row * self.cols + col];
                (i != usize::MAX).then_some(i)
            }
            Storage::Rows(v) => {
                let intervals = &v[row];
                let i = intervals.partition_point(|s| s.end <= col);
                intervals.get(i).filter(|s| s.start <= col).map(|s| s.owner)
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn cell(r: usize, c: usize, h: usize, w: usize, text: &str) -> Value {
        json!({"start_row_offset_idx":r,"end_row_offset_idx":r+h,"start_col_offset_idx":c,"end_col_offset_idx":c+w,"row_span":h,"col_span":w,"text":text})
    }
    #[test]
    fn generated_rectangles_match_direct_oracle() {
        for n in 1..65 {
            let mut values = vec![];
            for r in 0..n {
                for c in 0..n {
                    if (r + c) % 3 != 0 {
                        values.push(cell(r, c, 1, 1, "α"));
                    }
                }
            }
            let data = TableData {
                num_rows: Some(n as i64),
                num_cols: Some(n as i64),
                table_cells: Some(values),
                ..Default::default()
            };
            let idx = TableIndex::new(&data).unwrap();
            for r in 0..n {
                for c in 0..n {
                    let expected = idx
                        .cells()
                        .iter()
                        .position(|x| x.row <= r && r < x.end_row && x.col <= c && c < x.end_col);
                    assert_eq!(idx.owner(r, c), expected);
                }
            }
        }
    }
    #[test]
    fn span_and_sparse_path() {
        let data = TableData {
            num_rows: Some(512),
            num_cols: Some(512),
            table_cells: Some(vec![cell(0, 0, 256, 512, "中"), cell(256, 0, 256, 128, "")]),
            ..Default::default()
        };
        let idx = TableIndex::new(&data).unwrap();
        assert!(matches!(&idx.storage, Storage::Rows(_)));
        assert_eq!(idx.owner(255, 511), Some(0));
        assert_eq!(idx.owner(511, 127), Some(1));
        assert_eq!(idx.owner(511, 128), None);
        assert_eq!(idx.cells()[1].text(), "");
    }
    #[test]
    fn rejects_overlap_bad_spans_and_unbounded() {
        let mut data = TableData {
            table_cells: Some(vec![cell(0, 0, 2, 2, "A"), cell(1, 1, 1, 1, "B")]),
            ..Default::default()
        };
        assert!(matches!(
            TableIndex::new(&data),
            Err(TableIndexError::Overlap(_))
        ));
        data.table_cells = Some(vec![cell(0, 0, 1, 1, "A")]);
        data.table_cells.as_mut().unwrap()[0]["row_span"] = json!(2);
        assert!(matches!(
            TableIndex::new(&data),
            Err(TableIndexError::InvalidCell(0))
        ));
        data.table_cells = None;
        data.num_rows = Some(i64::MAX);
        data.num_cols = Some(2);
        assert!(matches!(
            TableIndex::new(&data),
            Err(TableIndexError::TooLarge)
        ));
    }
}
