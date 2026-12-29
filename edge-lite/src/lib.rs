//! Stateless edge document conversion using exact existing native source.
//! No file, network, model, ZIP/Office/PDF, OCR, browser, or cache.
#![deny(unsafe_code)]
// Only explicitly named WASM ABI exports need a narrowly scoped symbol-attribute exception; no unsafe blocks.
#![allow(dead_code)] // the source modules also expose richer native surfaces.
#[path = "../../src/ast.rs"]
mod ast;
#[path = "html_core.rs"]
mod html;
#[path = "../../src/ical.rs"]
mod ical;
#[path = "../../src/mathml.rs"]
mod mathml;
#[path = "../../src/mdwrite.rs"]
mod mdwrite;
#[path = "../../src/text_documents.rs"]
mod text_documents;
#[path = "../../src/webvtt.rs"]
mod webvtt;

pub const MAX_INPUT: usize = 64 * 1024;
pub const MAX_OUTPUT: usize = 256 * 1024;
const MAX_HTML_MARKERS: usize = 128;
const MAX_CSV_PADDED_CELLS: usize = 32_768;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Format {
    Text = 1,
    Markdown = 2,
    Csv = 3,
    Html = 4,
    Vtt = 5,
    Ical = 6,
}
impl Format {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "txt" | "text" => Self::Text,
            "md" | "markdown" => Self::Markdown,
            "csv" => Self::Csv,
            "html" | "htm" | "xhtml" => Self::Html,
            "vtt" | "webvtt" => Self::Vtt,
            "ics" | "ical" | "icalendar" | "ifb" => Self::Ical,
            _ => return None,
        })
    }
    fn from_code(s: u32) -> Option<Self> {
        Some(match s {
            1 => Self::Text,
            2 => Self::Markdown,
            3 => Self::Csv,
            4 => Self::Html,
            5 => Self::Vtt,
            6 => Self::Ical,
            _ => return None,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Error {
    Unsupported = 1,
    InputLimit = 2,
    InvalidInput = 3,
    OutputLimit = 4,
}
impl Error {
    pub fn code(self) -> u32 {
        self as u32
    }
}

fn valid_utf8(data: &[u8]) -> Result<&str, Error> {
    let s = std::str::from_utf8(data).map_err(|_| Error::InvalidInput)?;
    if s.contains('\0') {
        return Err(Error::InvalidInput);
    }
    Ok(s)
}
// The existing parser permits toggling a quote inside an unquoted field.
// Edge admits only an unambiguous field grammar; native conversion remains
// byte-for-byte unchanged. Also reject tied nonzero first-row dialect counts.
fn check_csv_shape(s: &str, delimiter: char) -> Result<(), Error> {
    #[derive(PartialEq, Eq, Copy, Clone)]
    enum State {
        Start,
        Unquoted,
        Quoted,
        AfterQuote,
    }
    let mut state = State::Start;
    let mut first = true;
    let mut counts = [0usize; 3];
    let mut iter = s.chars().peekable();
    while let Some(ch) = iter.next() {
        if ch == '\0' {
            return Err(Error::InvalidInput);
        }
        if state == State::Quoted {
            if ch == '"' {
                if iter.peek() == Some(&'"') {
                    iter.next();
                } else {
                    state = State::AfterQuote;
                }
            }
            continue;
        }
        if first {
            match ch {
                ',' => counts[0] += 1,
                ';' => counts[1] += 1,
                '\t' => counts[2] += 1,
                _ => {}
            }
        }
        if ch == delimiter {
            state = State::Start;
            continue;
        }
        if ch == '\n' || (ch == '\r' && iter.peek() == Some(&'\n')) {
            if ch == '\r' {
                iter.next();
            }
            state = State::Start;
            first = false;
            continue;
        }
        if ch == '\r' {
            return Err(Error::InvalidInput);
        }
        match (state, ch) {
            (State::Start, '"') => state = State::Quoted,
            (State::Start, _) => state = State::Unquoted,
            (State::Unquoted, '"') | (State::AfterQuote, _) => return Err(Error::InvalidInput),
            _ => {}
        }
    }
    let max = *counts.iter().max().unwrap_or(&0);
    if state == State::Quoted || (max > 0 && counts.iter().filter(|&x| *x == max).count() > 1) {
        return Err(Error::InvalidInput);
    }
    Ok(())
}
fn csv(data: &[u8]) -> Result<String, Error> {
    use text_documents::*;
    let decoded = decode_csv(data).map_err(|_| Error::InvalidInput)?;
    let delimiter = csv_delimiter(&decoded);
    check_csv_shape(&decoded, delimiter)?;
    let rows = csv_rows(&decoded, delimiter).map_err(|_| Error::InvalidInput)?;
    // Ragged tables pad to the maximum row width. Bound the product before
    // native markdown_table() can amplify a short hostile input quadratically.
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let cells = rows.len().checked_mul(width).ok_or(Error::OutputLimit)?;
    if cells > MAX_CSV_PADDED_CELLS {
        return Err(Error::OutputLimit);
    }
    let mut bound = 2usize
        .saturating_mul(rows.len())
        .saturating_add(6usize.saturating_mul(width))
        .saturating_add(3usize.saturating_mul(cells))
        .saturating_add(2);
    for cell in rows.iter().flatten() {
        // Exact upper bound over the native cell escape rules, including CRLF.
        let mut chars = cell.chars().peekable();
        while let Some(c) = chars.next() {
            let n = match c {
                '|' => 2,
                '\n' => 4,
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    4
                }
                other => other.len_utf8(),
            };
            bound = bound.saturating_add(n);
        }
    }
    if bound > MAX_OUTPUT {
        return Err(Error::OutputLimit);
    }
    Ok(markdown_table(&rows))
}
pub fn convert(format: Format, data: &[u8]) -> Result<String, Error> {
    if data.len() > MAX_INPUT {
        return Err(Error::InputLimit);
    }
    let out = match format {
        Format::Text | Format::Markdown => valid_utf8(data)?.to_owned(),
        Format::Csv => csv(data)?,
        Format::Html => {
            valid_utf8(data)?;
            // Every DOM element consumes at least one '<'. Bound total markers to
            // avoid deep recursive DOM/drop and table output amplification.
            if data.iter().filter(|&&b| b == b'<').count() > MAX_HTML_MARKERS {
                return Err(Error::InputLimit);
            }
            html::reader::to_markdown_document(data)
        }
        Format::Vtt => {
            let text = valid_utf8(data)?;
            let text = text.strip_prefix('\u{feff}').unwrap_or(text);
            let header = text
                .lines()
                .find(|line| !line.trim().is_empty())
                .ok_or(Error::InvalidInput)?;
            let suffix = header.strip_prefix("WEBVTT").ok_or(Error::InvalidInput)?;
            if !suffix.is_empty() && !suffix.starts_with(char::is_whitespace) {
                return Err(Error::InvalidInput);
            }
            webvtt::to_markdown(data).map_err(|_| Error::InvalidInput)?
        }
        Format::Ical => {
            let text = valid_utf8(data)?;
            // Native parser accepts a later root and replaces the prior one.
            // Edge refuses ambiguous concatenated calendars, never drops one.
            if text
                .lines()
                .filter(|line| line.trim_end().eq_ignore_ascii_case("BEGIN:VCALENDAR"))
                .count()
                != 1
            {
                return Err(Error::InvalidInput);
            }
            ical::to_markdown(data).map_err(|_| Error::InvalidInput)?
        }
    };
    if out.len() > MAX_OUTPUT {
        return Err(Error::OutputLimit);
    }
    Ok(out)
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::*;
    use std::cell::RefCell;
    struct Frame {
        input: Vec<u8>,
        output: Vec<u8>,
        valid: bool,
    }
    thread_local! {static FRAME:RefCell<Frame>=const{RefCell::new(Frame{input:Vec::new(),output:Vec::new(),valid:false})};}
    // Host writes exactly len bytes to module-owned memory between calls.
    // No raw-pointer dereference, free, caller-controlled pointer, or unsafe.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn input_reserve(len: u32) -> u32 {
        FRAME.with(|f| {
            let mut f = f.borrow_mut();
            f.input.clear();
            f.output.clear();
            f.valid = (len as usize) <= MAX_INPUT;
            if !f.valid {
                return 0;
            }
            f.input.resize(len as usize, 0);
            f.input.as_mut_ptr() as u32
        })
    }
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn convert_document(code: u32) -> u32 {
        FRAME.with(|f| {
            let mut f = f.borrow_mut();
            f.output.clear();
            if !f.valid {
                return Error::InputLimit.code();
            }
            let Some(format) = Format::from_code(code) else {
                return Error::Unsupported.code();
            };
            match convert(format, &f.input) {
                Ok(out) => {
                    f.output = out.into_bytes();
                    0
                }
                Err(e) => e.code(),
            }
        })
    }
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn output_ptr() -> u32 {
        FRAME.with(|f| f.borrow().output.as_ptr() as u32)
    }
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn output_len() -> u32 {
        FRAME.with(|f| f.borrow().output.len() as u32)
    }
}
