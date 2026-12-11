//! WebVTT (`.vtt`) subtitle and transcript reader.
//!
//! A cue is a timing line (`start --> end [settings]`) followed by its text lines; `NOTE`,
//! `STYLE` and `REGION` blocks are metadata and are skipped. The reader returns the cues as
//! structured data and renders them as one Markdown paragraph per cue, prefixed with its time
//! range. Inline cue markup (`<v Speaker>`, `<c.class>`) is kept as text.
//!
//! Limits: 64 MiB input, 1,000,000 cues. A malformed timing line is an error that names it;
//! an empty transcript is not an error.

use std::fmt::Write as _;

/// 64 MiB: a week of subtitles is a few MiB.
const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
/// Bounds the cue vector on hostile input.
const MAX_CUES: usize = 1_000_000;

/// One WebVTT cue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    /// The optional cue identifier line.
    pub id: Option<String>,
    /// Start timestamp, as written (`00:00:01.000` or `00:01.000`).
    pub start: String,
    /// End timestamp, as written.
    pub end: String,
    /// Cue settings after the end timestamp (`align:start position:10%`), kept raw.
    pub settings: String,
    /// The cue's text lines, joined with `\n`.
    pub text: String,
}

/// A parsed WebVTT file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transcript {
    pub cues: Vec<Cue>,
}

impl Transcript {
    /// One paragraph per cue: `[start --> end] text`, cue lines joined with a space.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        for cue in &self.cues {
            if !out.is_empty() {
                out.push('\n');
            }
            let text = cue
                .text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(out, "[{} --> {}] {}", cue.start, cue.end, text);
        }
        out
    }
}

/// Parses WebVTT bytes.
pub fn parse(data: &[u8]) -> Result<Transcript, String> {
    if data.len() > MAX_INPUT_BYTES {
        return Err(format!(
            "WebVTT input is {} bytes; the limit is {}",
            data.len(),
            MAX_INPUT_BYTES
        ));
    }
    let text = String::from_utf8_lossy(data);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut lines = text
        .lines()
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .peekable();
    while lines.peek().is_some_and(|line| line.trim().is_empty()) {
        lines.next();
    }
    let header = lines.next().ok_or("empty WebVTT input")?;
    if !header.starts_with("WEBVTT") {
        return Err("not a WebVTT file: the first line must start with WEBVTT".into());
    }
    let mut transcript = Transcript::default();
    let mut block: Vec<&str> = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            push_block(&block, &mut transcript)?;
            block.clear();
        } else {
            block.push(line);
        }
    }
    push_block(&block, &mut transcript)?;
    Ok(transcript)
}

/// Parses WebVTT bytes and renders the Markdown transcript.
pub fn to_markdown(data: &[u8]) -> Result<String, String> {
    Ok(parse(data)?.to_markdown())
}

fn push_block(block: &[&str], transcript: &mut Transcript) -> Result<(), String> {
    if block.is_empty() {
        return Ok(());
    }
    let first = block[0].trim_start();
    if first.starts_with("NOTE") || first.starts_with("STYLE") || first.starts_with("REGION") {
        return Ok(());
    }
    let Some(timing) = block.iter().position(|line| line.contains("-->")) else {
        return Ok(());
    };
    if timing > 1 {
        return Err(format!(
            "WebVTT cue has {timing} lines before its timing line"
        ));
    }
    let (start, end, settings) = parse_timing(block[timing].trim())?;
    if transcript.cues.len() >= MAX_CUES {
        return Err(format!("WebVTT input has more than {MAX_CUES} cues"));
    }
    transcript.cues.push(Cue {
        id: if timing == 1 {
            Some(block[0].trim().to_string())
        } else {
            None
        },
        start,
        end,
        settings,
        text: block[timing + 1..].join("\n"),
    });
    Ok(())
}

fn parse_timing(line: &str) -> Result<(String, String, String), String> {
    let (left, right) = line
        .split_once("-->")
        .ok_or_else(|| format!("WebVTT cue without a --> timing line: {line}"))?;
    let start = left.trim();
    if !is_timestamp(start) {
        return Err(format!("WebVTT cue start is not a timestamp: {start}"));
    }
    let mut words = right.split_whitespace();
    let end = words
        .next()
        .ok_or_else(|| format!("WebVTT cue has no end timestamp: {line}"))?;
    if !is_timestamp(end) {
        return Err(format!("WebVTT cue end is not a timestamp: {end}"));
    }
    let settings = words.collect::<Vec<_>>().join(" ");
    Ok((start.to_string(), end.to_string(), settings))
}

/// `HH:MM:SS.mmm` or `MM:SS.mmm`; the fractional part is optional but, when present, three digits.
fn is_timestamp(value: &str) -> bool {
    let parts: Vec<&str> = value.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return false;
    }
    for part in &parts[..parts.len() - 1] {
        if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    let last = parts[parts.len() - 1];
    let (seconds, millis) = match last.split_once('.') {
        Some((seconds, millis)) => (seconds, Some(millis)),
        None => (last, None),
    };
    if seconds.len() != 2 || !seconds.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    millis.is_none_or(|m| m.len() == 3 && m.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_cue_with_settings() {
        let transcript =
            parse(b"WEBVTT\n\n00:00:01.000 --> 00:00:03.500 align:start\nHello\nworld\n").unwrap();
        assert_eq!(transcript.cues.len(), 1);
        assert_eq!(transcript.cues[0].start, "00:00:01.000");
        assert_eq!(transcript.cues[0].end, "00:00:03.500");
        assert_eq!(transcript.cues[0].settings, "align:start");
        assert_eq!(transcript.cues[0].text, "Hello\nworld");
        assert_eq!(
            transcript.to_markdown(),
            "[00:00:01.000 --> 00:00:03.500] Hello world\n"
        );
    }

    #[test]
    fn skips_note_style_and_region_blocks() {
        let transcript = parse(
            b"WEBVTT\n\nNOTE this is a comment\nsecond line\n\nSTYLE\n::cue { color: red }\n\nREGION\nid:speaker\n\n00:01.000 --> 00:02.000\nHi\n",
        )
        .unwrap();
        assert_eq!(transcript.cues.len(), 1);
        assert_eq!(transcript.cues[0].start, "00:01.000");
        assert_eq!(transcript.cues[0].text, "Hi");
    }

    #[test]
    fn keeps_the_cue_identifier() {
        let transcript = parse(b"WEBVTT\n\nintro\n00:00:00.000 --> 00:00:01.000\nHi\n").unwrap();
        assert_eq!(transcript.cues[0].id.as_deref(), Some("intro"));
    }

    #[test]
    fn accepts_a_bom_and_crlf() {
        let transcript =
            parse(b"\xef\xbb\xbfWEBVTT\r\n\r\n00:00:00.000 --> 00:00:01.000\r\nHi\r\n").unwrap();
        assert_eq!(transcript.cues.len(), 1);
        assert_eq!(transcript.cues[0].text, "Hi");
    }

    #[test]
    fn a_header_only_file_is_an_empty_transcript() {
        let transcript = parse(b"WEBVTT\n").unwrap();
        assert!(transcript.cues.is_empty());
        assert_eq!(transcript.to_markdown(), "");
    }

    #[test]
    fn rejects_a_missing_header() {
        assert!(parse(b"00:00:00.000 --> 00:00:01.000\nHi\n").is_err());
        assert!(parse(b"").is_err());
    }

    #[test]
    fn rejects_a_malformed_timestamp() {
        let error = parse(b"WEBVTT\n\n0:0:1 --> 00:00:02.000\nHi\n").unwrap_err();
        assert!(error.contains("start is not a timestamp"), "{error}");
        let error = parse(b"WEBVTT\n\n00:00:01.000 --> soon\nHi\n").unwrap_err();
        assert!(error.contains("end is not a timestamp"), "{error}");
    }

    #[test]
    fn rejects_more_than_one_line_before_the_timing() {
        let error = parse(b"WEBVTT\n\nid\nextra\n00:00:00.000 --> 00:00:01.000\nHi\n").unwrap_err();
        assert!(error.contains("before its timing line"), "{error}");
    }

    #[test]
    fn mutated_and_random_input_never_panics() {
        let valid = b"WEBVTT\n\nid\n00:00:01.000 --> 00:00:03.500 align:start\nHello\nworld\n\n00:00:04.000 --> 00:00:05.000\nBye\n";
        for index in 0..valid.len() {
            for mask in [0x01u8, 0x80, 0xff] {
                let mut mutated = valid.to_vec();
                mutated[index] ^= mask;
                let _ = parse(&mutated);
            }
        }
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for length in 0..256 {
            let mut bytes = Vec::with_capacity(length);
            for _ in 0..length {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                bytes.push(state as u8);
            }
            let _ = parse(&bytes);
        }
    }
}
