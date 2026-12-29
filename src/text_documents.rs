//! Shared pure CSV/table conversion, lifted unchanged from document.rs.
//! Native document conversion and the bounded edge adapter use the same code.
use std::io::Write;

/// Appends a table cell: `|` is escaped and a line break inside the cell (a quoted CSV field, an
/// Excel cell with Alt+Enter) becomes `<br>`, because a raw newline would end the table row.
pub(crate) fn push_table_cell(line: &mut String, v: &str) {
    let mut chars = v.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '|' => line.push_str("\\|"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                line.push_str("<br>");
            }
            '\n' => line.push_str("<br>"),
            other => line.push(other),
        }
    }
}

pub(crate) fn markdown_table(rows: &[Vec<String>]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    for (row_index, row) in rows.iter().enumerate() {
        out.push('|');
        for col in 0..width {
            out.push(' ');
            push_table_cell(&mut out, row.get(col).map_or("", String::as_str));
            out.push_str(" |");
        }
        out.push('\n');
        if row_index == 0 {
            out.push('|');
            for _ in 0..width {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out
}

pub(crate) fn csv_delimiter(data: &str) -> char {
    let mut counts = [0usize; 3];
    let mut quoted = false;
    let mut chars = data.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            if quoted && chars.peek() == Some(&'"') {
                chars.next();
            } else {
                quoted = !quoted;
            }
        } else if !quoted {
            if ch == '\n' {
                break;
            }
            match ch {
                ',' => counts[0] += 1,
                ';' => counts[1] += 1,
                '\t' => counts[2] += 1,
                _ => {}
            }
        }
    }
    [',', ';', '\t'][counts
        .iter()
        .enumerate()
        .max_by_key(|(index, count)| (*count, usize::MAX - index))
        .map_or(0, |(index, _)| index)]
}

pub(crate) fn decode_csv(data: &[u8]) -> Result<String, String> {
    if data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[0xfe, 0xff]) {
        let little = data[0] == 0xff;
        let payload = &data[2..];
        if payload.len() % 2 == 1 {
            return Err("odd UTF-16 CSV byte length".into());
        }
        let units: Vec<u16> = payload
            .chunks_exact(2)
            .map(|pair| {
                if little {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        String::from_utf16(&units).map_err(|e| e.to_string())
    } else {
        String::from_utf8(
            data.strip_prefix(&[0xef, 0xbb, 0xbf])
                .unwrap_or(data)
                .to_vec(),
        )
        .map_err(|e| e.to_string())
    }
}

pub(crate) fn csv_rows(data: &str, delimiter: char) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = data.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ch if ch == delimiter && !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            '\r' if !quoted && chars.peek() == Some(&'\n') => {}
            _ => cell.push(ch),
        }
    }
    if quoted {
        return Err("unterminated CSV quote".into());
    }
    if !row.is_empty() || !cell.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    Ok(rows)
}

pub(crate) fn write_csv_rows<W: Write>(rows: &[Vec<String>], out: &mut W) -> Result<(), String> {
    if rows.is_empty() {
        return Ok(());
    }
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let mut line = String::with_capacity(8 * cols + 16);
    // Header row (row 0).
    line.push('|');
    for c in 0..cols {
        line.push(' ');
        push_table_cell(&mut line, rows[0].get(c).map(String::as_str).unwrap_or(""));
        line.push_str(" |");
    }
    line.push('\n');
    out.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    // Separator.
    line.clear();
    line.push('|');
    for _ in 0..cols {
        line.push_str(" --- |");
    }
    line.push('\n');
    out.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    // Data rows.
    for row in rows.iter().skip(1) {
        line.clear();
        line.push('|');
        for c in 0..cols {
            line.push(' ');
            push_table_cell(&mut line, row.get(c).map(String::as_str).unwrap_or(""));
            line.push_str(" |");
        }
        line.push('\n');
        out.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

