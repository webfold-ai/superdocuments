//! MIME email (`.eml`) reader.
//!
//! Reads RFC 5322 headers and walks the MIME tree: multipart boundaries, base64 and
//! quoted-printable transfer encodings, and charsets through `encoding_rs`. The body renders as
//! Markdown - `text/plain` as-is, `text/html` through the HTML reader - and attachment parts
//! are listed by name, media type and decoded size.
//!
//! Not read: Outlook `.msg` (a compound file, not MIME), encrypted parts (S/MIME, PGP), and
//! remote resources. `message/rfc822` is listed as an attachment, not recursed. Header text in
//! an unknown charset is decoded as UTF-8 with replacement characters.
//!
//! Limits: 64 MiB input, 1,000 MIME parts, nesting depth 20.

use std::fmt::Write as _;

const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
const MAX_PARTS: usize = 1_000;
const MAX_DEPTH: usize = 20;

/// One attachment part: its name, media type and decoded size in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub filename: String,
    pub media_type: String,
    pub size: usize,
}

/// A parsed MIME message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email {
    /// Top-level headers, unfolded and with encoded words decoded, in file order.
    pub headers: Vec<(String, String)>,
    /// The rendered Markdown body (plain text preferred, HTML converted when it is all there is).
    pub body: String,
    pub attachments: Vec<Attachment>,
}

impl Email {
    /// The first header with this name (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Markdown: a title, the addressing headers, the body and an attachment list.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let subject = self.header("subject").unwrap_or("(no subject)");
        let _ = writeln!(out, "# {subject}\n");
        for name in ["from", "to", "cc", "bcc", "reply-to", "date"] {
            for (key, value) in &self.headers {
                if key.eq_ignore_ascii_case(name) {
                    let _ = writeln!(out, "- **{}:** {}", display_name(key), value);
                }
            }
        }
        out.push('\n');
        if !self.body.is_empty() {
            out.push_str(&self.body);
            out.push('\n');
        }
        if !self.attachments.is_empty() {
            out.push_str("\n## Attachments\n\n");
            for attachment in &self.attachments {
                let _ = writeln!(
                    out,
                    "- {} ({}, {} bytes)",
                    attachment.filename, attachment.media_type, attachment.size
                );
            }
        }
        out
    }
}

/// Parses a MIME message.
pub fn parse(data: &[u8]) -> Result<Email, String> {
    if data.len() > MAX_INPUT_BYTES {
        return Err(format!(
            "email input is {} bytes; the limit is {}",
            data.len(),
            MAX_INPUT_BYTES
        ));
    }
    let mut contents = Vec::new();
    let mut attachments = Vec::new();
    let mut parts = 0usize;
    walk(data, &mut contents, &mut attachments, &mut parts, 0)?;
    let (head, _) = split_head_body(data);
    Ok(Email {
        headers: parse_headers(head),
        body: compose(&contents).trim().to_string(),
        attachments,
    })
}

/// Parses a MIME message and renders the Markdown form.
pub fn to_markdown(data: &[u8]) -> Result<String, String> {
    Ok(parse(data)?.to_markdown())
}

#[derive(Debug)]
enum Content {
    Plain(String),
    Html(String),
}

fn walk(
    data: &[u8],
    out: &mut Vec<Content>,
    attachments: &mut Vec<Attachment>,
    parts: &mut usize,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("MIME nesting deeper than {MAX_DEPTH}"));
    }
    *parts += 1;
    if *parts > MAX_PARTS {
        return Err(format!("more than {MAX_PARTS} MIME parts"));
    }
    let (head, body) = split_head_body(data);
    let headers = parse_headers(head);
    let content_type = find_header(&headers, "content-type").unwrap_or("text/plain");
    let (media_type, params) = parse_content_type(content_type);
    let encoding = find_header(&headers, "content-transfer-encoding")
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    if media_type.starts_with("multipart/") {
        let Some(boundary) = param(&params, "boundary") else {
            // A broken multipart header loses less if the body is kept as text than if the
            // whole message fails.
            out.push(Content::Plain(decode_text(body, None)));
            return Ok(());
        };
        let children = split_parts(body, boundary);
        let mut child_contents = Vec::new();
        for child in children {
            walk(child, &mut child_contents, attachments, parts, depth + 1)?;
        }
        if media_type == "multipart/alternative" {
            if let Some(best) = pick_best(child_contents) {
                out.push(best);
            }
        } else {
            out.extend(child_contents);
        }
        return Ok(());
    }

    let decoded = decode_transfer(body, &encoding);
    if media_type == "message/rfc822" {
        attachments.push(Attachment {
            filename: attachment_name(&headers, "(attached message)"),
            media_type,
            size: decoded.len(),
        });
        return Ok(());
    }
    if media_type.starts_with("text/") {
        let text = decode_text(&decoded, param(&params, "charset"));
        if media_type == "text/html" {
            out.push(Content::Html(text));
        } else {
            out.push(Content::Plain(text));
        }
        return Ok(());
    }
    let filename = attachment_name_opt(&headers);
    let disposition = find_header(&headers, "content-disposition")
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_default();
    if filename.is_some() || disposition.starts_with("attachment") {
        attachments.push(Attachment {
            filename: filename.unwrap_or_else(|| "(unnamed)".to_string()),
            media_type,
            size: decoded.len(),
        });
    }
    Ok(())
}

fn pick_best(contents: Vec<Content>) -> Option<Content> {
    let mut empty_plain = None;
    let mut html = None;
    for content in contents {
        match content {
            Content::Plain(text) if !text.trim().is_empty() => return Some(Content::Plain(text)),
            Content::Plain(text) => empty_plain = empty_plain.or(Some(Content::Plain(text))),
            Content::Html(text) => html = html.or(Some(Content::Html(text))),
        }
    }
    html.or(empty_plain)
}

fn compose(contents: &[Content]) -> String {
    let mut plains = String::new();
    for content in contents {
        if let Content::Plain(text) = content {
            if !text.trim().is_empty() {
                if !plains.is_empty() {
                    plains.push_str("\n\n");
                }
                plains.push_str(text.trim_end());
            }
        }
    }
    if !plains.is_empty() {
        return plains;
    }
    let mut html = String::new();
    for content in contents {
        if let Content::Html(text) = content {
            if !html.is_empty() {
                html.push_str("\n\n");
            }
            html.push_str(&crate::html::reader::to_markdown_document(text.as_bytes()));
        }
    }
    html
}

fn split_head_body(data: &[u8]) -> (&[u8], &[u8]) {
    let mut index = 0;
    while index < data.len() {
        if data[index..].starts_with(b"\r\n\r\n") {
            return (&data[..index], &data[index + 4..]);
        }
        if data[index..].starts_with(b"\n\n") {
            return (&data[..index], &data[index + 2..]);
        }
        index += 1;
    }
    (data, &[])
}

fn parse_headers(head: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(head).replace("\r\n", "\n");
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        if line.is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(last) = headers.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), decode_encoded_words(value.trim())));
        }
    }
    headers
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn param<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn parse_content_type(value: &str) -> (String, Vec<(String, String)>) {
    let mut pieces = split_unquoted(value, ';').into_iter();
    let media = pieces.next().unwrap_or("").trim().to_ascii_lowercase();
    let media = if media.is_empty() {
        "text/plain".to_string()
    } else {
        media
    };
    let params = pieces
        .filter_map(|piece| {
            piece.split_once('=').map(|(key, value)| {
                (
                    key.trim().to_ascii_lowercase(),
                    value.trim().trim_matches('"').to_string(),
                )
            })
        })
        .collect();
    (media, params)
}

/// Splits on `separator` outside double quotes.
fn split_unquoted(value: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    for (index, character) in value.char_indices() {
        match character {
            '"' => quoted = !quoted,
            c if c == separator && !quoted => {
                parts.push(&value[start..index]);
                start = index + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&value[start..]);
    parts
}

/// Splits a multipart body on its boundary lines. The closing `--boundary--` ends the body.
fn split_parts<'a>(body: &'a [u8], boundary: &str) -> Vec<&'a [u8]> {
    let delimiter = format!("--{boundary}");
    let delimiter = delimiter.as_bytes();
    let mut parts = Vec::new();
    let mut position = 0usize;
    let mut part_start: Option<usize> = None;
    while position <= body.len() {
        let line_end = body[position..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map(|offset| position + offset)
            .unwrap_or(body.len());
        let mut line = &body[position..line_end];
        if let Some(stripped) = line.strip_suffix(b"\r") {
            line = stripped;
        }
        let is_delimiter = line == delimiter;
        let is_close = line.len() == delimiter.len() + 2
            && line.starts_with(delimiter)
            && line.ends_with(b"--");
        if is_delimiter || is_close {
            if let Some(start) = part_start {
                let mut end = position;
                if end > start && body[end - 1] == b'\n' {
                    end -= 1;
                }
                if end > start && body[end - 1] == b'\r' {
                    end -= 1;
                }
                parts.push(&body[start..end]);
            }
            part_start = if is_delimiter {
                Some((line_end + 1).min(body.len()))
            } else {
                None
            };
            if is_close {
                break;
            }
        }
        if line_end == body.len() {
            break;
        }
        position = line_end + 1;
    }
    parts
}

fn decode_transfer(body: &[u8], encoding: &str) -> Vec<u8> {
    match encoding.trim().to_ascii_lowercase().as_str() {
        "base64" => decode_base64(body),
        "quoted-printable" => decode_quoted_printable(body),
        _ => body.to_vec(),
    }
}

fn decode_base64(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for &byte in input {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        } as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

fn decode_quoted_printable(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        if input[index] != b'=' {
            out.push(input[index]);
            index += 1;
            continue;
        }
        if input[index..].starts_with(b"=\r\n") {
            index += 3;
        } else if input[index..].starts_with(b"=\n") {
            index += 2;
        } else if index + 2 < input.len() {
            match (hex_value(input[index + 1]), hex_value(input[index + 2])) {
                (Some(high), Some(low)) => {
                    out.push(high * 16 + low);
                    index += 3;
                }
                _ => {
                    out.push(b'=');
                    index += 1;
                }
            }
        } else {
            out.push(b'=');
            index += 1;
        }
    }
    out
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_text(bytes: &[u8], charset: Option<&str>) -> String {
    let encoding = charset
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    let (text, _, _) = encoding.decode(bytes);
    text.into_owned()
}

/// RFC 2047 encoded words (`=?charset?B?text?=` or `=?charset?Q?text?=`).
fn decode_encoded_words(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("=?") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let mut fields = after.splitn(3, '?');
        let charset = fields.next().unwrap_or("");
        let encoding = fields.next().unwrap_or("");
        let tail = fields.next().unwrap_or("");
        let Some(end) = tail.find("?=") else {
            out.push_str("=?");
            rest = after;
            continue;
        };
        let text = &tail[..end];
        let bytes = match encoding.to_ascii_uppercase().as_str() {
            "B" => decode_base64(text.as_bytes()),
            "Q" => decode_q(text),
            _ => text.as_bytes().to_vec(),
        };
        out.push_str(&decode_text(&bytes, Some(charset)));
        rest = &tail[end + 2..];
        // Whitespace between adjacent encoded words is not part of the text.
        let trimmed = rest.trim_start_matches([' ', '\t']);
        if trimmed.starts_with("=?") {
            rest = trimmed;
        }
    }
    out.push_str(rest);
    out
}

fn decode_q(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'_' => {
                out.push(b' ');
                index += 1;
            }
            b'=' if index + 2 < bytes.len() => {
                match (hex_value(bytes[index + 1]), hex_value(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        out.push(high * 16 + low);
                        index += 3;
                    }
                    _ => {
                        out.push(b'=');
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    out
}

fn attachment_name_opt(headers: &[(String, String)]) -> Option<String> {
    if let Some(disposition) = find_header(headers, "content-disposition") {
        let (_, params) = parse_content_type(disposition);
        if let Some(name) = param(&params, "filename") {
            return Some(decode_encoded_words(name));
        }
    }
    if let Some(content_type) = find_header(headers, "content-type") {
        let (_, params) = parse_content_type(content_type);
        if let Some(name) = param(&params, "name") {
            return Some(decode_encoded_words(name));
        }
    }
    None
}

fn attachment_name(headers: &[(String, String)], fallback: &str) -> String {
    attachment_name_opt(headers).unwrap_or_else(|| fallback.to_string())
}

fn display_name(header: &str) -> String {
    match header.to_ascii_lowercase().as_str() {
        "from" => "From".into(),
        "to" => "To".into(),
        "cc" => "Cc".into(),
        "bcc" => "Bcc".into(),
        "reply-to" => "Reply-To".into(),
        "date" => "Date".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_plain_message() {
        let message = "From: Alice <alice@example.com>\r\nTo: Bob <bob@example.com>\r\nSubject: Hello\r\nDate: Wed, 10 Dec 2026 10:00:00 +0000\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello, world!\r\n";
        let email = parse(message.as_bytes()).unwrap();
        assert_eq!(email.header("subject"), Some("Hello"));
        assert_eq!(email.body, "Hello, world!");
        let markdown = email.to_markdown();
        assert!(markdown.starts_with("# Hello\n"), "{markdown}");
        assert!(
            markdown.contains("- **From:** Alice <alice@example.com>"),
            "{markdown}"
        );
        assert!(
            markdown.contains("- **To:** Bob <bob@example.com>"),
            "{markdown}"
        );
        assert!(
            markdown.contains("- **Date:** Wed, 10 Dec 2026 10:00:00 +0000"),
            "{markdown}"
        );
    }

    #[test]
    fn decodes_an_encoded_subject_and_a_base64_body() {
        let message = "Subject: =?UTF-8?B?Y2Fmw6k=?=\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\nSGVsbG8sIHdvcmxkIQ==\r\n";
        let email = parse(message.as_bytes()).unwrap();
        assert_eq!(email.header("subject"), Some("café"));
        assert_eq!(email.body, "Hello, world!");
    }

    #[test]
    fn decodes_quoted_printable() {
        let message = "Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\ncaf=C3=A9 soft=\r\nline\r\n";
        let email = parse(message.as_bytes()).unwrap();
        assert_eq!(email.body, "café softline");
    }

    #[test]
    fn multipart_alternative_prefers_plain_text() {
        let message = "Content-Type: multipart/alternative; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nplain body\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>html body</p>\r\n--b--\r\n";
        let email = parse(message.as_bytes()).unwrap();
        assert!(email.body.contains("plain body"), "{}", email.body);
        assert!(!email.body.contains("html body"), "{}", email.body);
    }

    #[test]
    fn an_html_only_message_is_converted() {
        let message = "Content-Type: text/html; charset=utf-8\r\n\r\n<h1>Title</h1><p>Hello <b>there</b></p>\r\n";
        let email = parse(message.as_bytes()).unwrap();
        assert!(email.body.contains("Title"), "{}", email.body);
        assert!(email.body.contains("there"), "{}", email.body);
    }

    #[test]
    fn lists_an_attachment_with_its_decoded_size() {
        let message = "Content-Type: multipart/mixed; boundary=\"m\"\r\n\r\n--m\r\nContent-Type: text/plain\r\n\r\nbody\r\n--m\r\nContent-Type: application/pdf; name=\"report.pdf\"\r\nContent-Disposition: attachment; filename=\"report.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQ=\r\n--m--\r\n";
        let email = parse(message.as_bytes()).unwrap();
        assert_eq!(email.body, "body");
        assert_eq!(
            email.attachments,
            vec![Attachment {
                filename: "report.pdf".into(),
                media_type: "application/pdf".into(),
                size: 8
            }]
        );
        let markdown = email.to_markdown();
        assert!(
            markdown.contains("- report.pdf (application/pdf, 8 bytes)"),
            "{markdown}"
        );
    }

    #[test]
    fn nests_mixed_inside_alternative() {
        let message = "Content-Type: multipart/mixed; boundary=\"outer\"\r\n\r\n--outer\r\nContent-Type: multipart/alternative; boundary=\"inner\"\r\n\r\n--inner\r\nContent-Type: text/plain\r\n\r\nfirst\r\n--inner\r\nContent-Type: text/html\r\n\r\n<p>second</p>\r\n--inner--\r\n--outer--\r\n";
        let email = parse(message.as_bytes()).unwrap();
        assert_eq!(email.body, "first");
    }

    #[test]
    fn a_multipart_without_a_boundary_keeps_the_body_as_text() {
        let message = "Content-Type: multipart/mixed\r\n\r\nnot really multipart\r\n";
        let email = parse(message.as_bytes()).unwrap();
        assert_eq!(email.body, "not really multipart");
    }

    #[test]
    fn headers_only_means_an_empty_body() {
        let message = "Subject: Nothing\r\nFrom: a@example.com\r\n";
        let email = parse(message.as_bytes()).unwrap();
        assert_eq!(email.header("subject"), Some("Nothing"));
        assert_eq!(email.body, "");
    }

    #[test]
    fn adjacent_encoded_words_join_without_a_space() {
        assert_eq!(
            decode_encoded_words("=?UTF-8?B?Y2Fm?= =?UTF-8?B?w6k=?="),
            "café"
        );
    }

    #[test]
    fn mutated_and_random_input_never_panics() {
        let valid = b"From: a@example.com\r\nSubject: =?UTF-8?B?Y2Fmw6k=?=\r\nContent-Type: multipart/alternative; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nbody\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>body</p>\r\n--b--\r\n";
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
