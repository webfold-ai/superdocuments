//! iCalendar (RFC 5545) reader for `.ics`, `.ical`, `.icalendar` and `.ifb`.
//!
//! Reads a VCALENDAR and its VEVENT, VTODO, VJOURNAL and VFREEBUSY components into structured
//! properties, unfolding continuation lines and keeping parameters (TZID, VALUE, ...) with
//! each property. `to_markdown` renders one section per component with its dates, people and
//! description; VALARM children are summarised under their parent.
//!
//! Not read: VTIMEZONE definitions (only a TZID is shown), recurrence expansion (RRULE is
//! printed, never expanded), attachments, and non-UTF-8 text is decoded lossily.
//!
//! Limits: 64 MiB input, 100,000 components, nesting depth 32.

use std::fmt::Write as _;

const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
const MAX_COMPONENTS: usize = 100_000;
const MAX_DEPTH: usize = 32;

/// One iCalendar property: `NAME;PARAM=VALUE:value`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub value: String,
}

/// One BEGIN/END component with its properties and nested components.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Component {
    pub kind: String,
    pub properties: Vec<Property>,
    pub children: Vec<Component>,
}

/// A parsed VCALENDAR: its own properties plus its top-level components.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Calendar {
    pub properties: Vec<Property>,
    pub components: Vec<Component>,
}

impl Calendar {
    /// The first property with this name (case-insensitive).
    pub fn property(&self, name: &str) -> Option<&Property> {
        self.properties
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// Markdown for every renderable component; the calendar name is the title when present.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        if let Some(name) = self.property("X-WR-CALNAME") {
            let name = unescape(&name.value);
            if !name.trim().is_empty() {
                let _ = writeln!(out, "# {}\n", name.trim());
            }
        }
        for component in &self.components {
            component.render(&mut out);
        }
        out
    }
}

impl Component {
    fn text(&self, name: &str) -> Option<String> {
        self.properties
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
            .map(|p| unescape(&p.value))
    }

    fn render(&self, out: &mut String) {
        let label = match self.kind.as_str() {
            "VEVENT" => "Event",
            "VTODO" => "Task",
            "VJOURNAL" => "Journal",
            "VFREEBUSY" => "Free/busy",
            _ => return,
        };
        let summary = self
            .text("SUMMARY")
            .unwrap_or_else(|| "(untitled)".to_string());
        let _ = writeln!(out, "## {}: {}\n", label, summary.trim());
        for name in [
            "DTSTART",
            "DTEND",
            "DUE",
            "DURATION",
            "STATUS",
            "LOCATION",
            "ORGANIZER",
            "ATTENDEE",
            "RRULE",
            "CATEGORIES",
            "UID",
        ] {
            for property in self.properties.iter().filter(|p| p.name == name) {
                let _ = writeln!(out, "- **{}:** {}", label_for(name), display(property));
            }
        }
        if let Some(description) = self.text("DESCRIPTION") {
            let description = description.trim();
            if !description.is_empty() {
                let _ = writeln!(out, "\n{description}\n");
            }
        }
        for child in &self.children {
            if child.kind == "VALARM" {
                let action = child.text("ACTION").unwrap_or_default();
                let trigger = child.text("TRIGGER").unwrap_or_default();
                let _ = writeln!(out, "- **Reminder:** {} {}", action.trim(), trigger.trim());
            }
        }
        out.push('\n');
    }
}

/// Parses iCalendar bytes.
pub fn parse(data: &[u8]) -> Result<Calendar, String> {
    if data.len() > MAX_INPUT_BYTES {
        return Err(format!(
            "iCalendar input is {} bytes; the limit is {}",
            data.len(),
            MAX_INPUT_BYTES
        ));
    }
    let text = String::from_utf8_lossy(data);
    let lines = unfold(&text);
    let mut stack: Vec<Component> = Vec::new();
    let mut calendar = Calendar::default();
    let mut components = 0usize;
    let mut saw_begin = false;
    for (index, line) in lines.iter().enumerate() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        if let Some(kind) = strip_prefix_ci(line, "BEGIN:") {
            saw_begin = true;
            components += 1;
            if components > MAX_COMPONENTS {
                return Err(format!(
                    "iCalendar input has more than {MAX_COMPONENTS} components"
                ));
            }
            if stack.len() >= MAX_DEPTH {
                return Err(format!("iCalendar nesting deeper than {MAX_DEPTH}"));
            }
            stack.push(Component {
                kind: kind.trim().to_ascii_uppercase(),
                ..Component::default()
            });
        } else if let Some(kind) = strip_prefix_ci(line, "END:") {
            let kind = kind.trim().to_ascii_uppercase();
            let done = stack.pop().ok_or_else(|| {
                format!("line {}: END:{kind} without a matching BEGIN", index + 1)
            })?;
            if done.kind != kind {
                return Err(format!(
                    "line {}: END:{kind} does not match BEGIN:{}",
                    index + 1,
                    done.kind
                ));
            }
            if let Some(parent) = stack.last_mut() {
                parent.children.push(done);
            } else if done.kind == "VCALENDAR" {
                calendar.properties = done.properties;
                calendar.components = done.children;
            } else {
                return Err(format!(
                    "line {}: component {} is outside VCALENDAR",
                    index + 1,
                    done.kind
                ));
            }
        } else if let Some(property) = parse_line(line) {
            let top = stack
                .last_mut()
                .ok_or_else(|| format!("line {}: property outside a component", index + 1))?;
            top.properties.push(property);
        }
    }
    if !saw_begin {
        return Err("not an iCalendar file: no BEGIN component".into());
    }
    if !stack.is_empty() {
        return Err(format!(
            "unterminated iCalendar component: {}",
            stack.last().map(|c| c.kind.as_str()).unwrap_or("")
        ));
    }
    Ok(calendar)
}

/// Parses iCalendar bytes and renders the Markdown sections.
pub fn to_markdown(data: &[u8]) -> Result<String, String> {
    Ok(parse(data)?.to_markdown())
}

/// RFC 5545 line folding: a line beginning with a space or tab continues the previous one.
fn unfold(text: &str) -> Vec<String> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    for raw in normalized.split('\n') {
        if (raw.starts_with(' ') || raw.starts_with('\t')) && !lines.is_empty() {
            if let Some(last) = lines.last_mut() {
                last.push_str(&raw[1..]);
            }
        } else {
            lines.push(raw.to_string());
        }
    }
    lines
}

fn strip_prefix_ci<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let bytes = line.as_bytes();
    if bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    {
        // The matched bytes are ASCII, so prefix.len() is a character boundary.
        Some(&line[prefix.len()..])
    } else {
        None
    }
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

fn parse_line(line: &str) -> Option<Property> {
    let colon = {
        let mut quoted = false;
        let mut found = None;
        for (index, character) in line.char_indices() {
            match character {
                '"' => quoted = !quoted,
                ':' if !quoted => {
                    found = Some(index);
                    break;
                }
                _ => {}
            }
        }
        found?
    };
    let head = &line[..colon];
    let value = &line[colon + 1..];
    let mut pieces = split_unquoted(head, ';').into_iter();
    let name = pieces.next()?.trim().to_ascii_uppercase();
    if name.is_empty() {
        return None;
    }
    let params = pieces
        .filter_map(|piece| {
            piece.split_once('=').map(|(key, value)| {
                (
                    key.trim().to_ascii_uppercase(),
                    value.trim().trim_matches('"').to_string(),
                )
            })
        })
        .collect();
    Some(Property {
        name,
        params,
        value: value.to_string(),
    })
}

/// RFC 5545 TEXT escaping: `\n`, `\,`, `\;`, `\\`.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut escaped = false;
    for character in value.chars() {
        if escaped {
            match character {
                'n' | 'N' => out.push('\n'),
                't' | 'T' => out.push('\t'),
                other => out.push(other),
            }
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else {
            out.push(character);
        }
    }
    if escaped {
        out.push('\\');
    }
    out
}

fn display(property: &Property) -> String {
    let mut value = unescape(&property.value);
    if property.name == "ATTENDEE" || property.name == "ORGANIZER" {
        if let Some(rest) = value.strip_prefix("mailto:") {
            value = rest.to_string();
        }
    }
    let value = value.trim();
    match property
        .params
        .iter()
        .find(|(key, _)| key == "TZID")
        .map(|(_, tzid)| tzid)
    {
        Some(tzid) => format!("{value} ({tzid})"),
        None => value.to_string(),
    }
}

fn label_for(name: &str) -> &str {
    match name {
        "DTSTART" => "Start",
        "DTEND" => "End",
        "DUE" => "Due",
        "DURATION" => "Duration",
        "STATUS" => "Status",
        "LOCATION" => "Location",
        "ORGANIZER" => "Organizer",
        "ATTENDEE" => "Attendee",
        "RRULE" => "Repeats",
        "CATEGORIES" => "Categories",
        "UID" => "UID",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENT: &str = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//Example//EN\r\n\
BEGIN:VEVENT\r\n\
UID:abc@example\r\n\
DTSTART;TZID=Australia/Hobart:20261210T100000\r\n\
DTEND;TZID=Australia/Hobart:20261210T110000\r\n\
SUMMARY:Review\\, round 2\r\n\
LOCATION:Room 1\r\n\
ORGANIZER:mailto:a@example.com\r\n\
ATTENDEE;CN=Bob:mailto:b@example.com\r\n\
DESCRIPTION:First line\\nSecond line\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn reads_an_event() {
        let calendar = parse(EVENT.as_bytes()).unwrap();
        assert_eq!(calendar.components.len(), 1);
        let event = &calendar.components[0];
        assert_eq!(event.kind, "VEVENT");
        let markdown = calendar.to_markdown();
        assert!(markdown.contains("## Event: Review, round 2"), "{markdown}");
        assert!(
            markdown.contains("**Start:** 20261210T100000 (Australia/Hobart)"),
            "{markdown}"
        );
        assert!(
            markdown.contains("**End:** 20261210T110000 (Australia/Hobart)"),
            "{markdown}"
        );
        assert!(markdown.contains("**Location:** Room 1"), "{markdown}");
        assert!(
            markdown.contains("**Organizer:** a@example.com"),
            "{markdown}"
        );
        assert!(
            markdown.contains("**Attendee:** b@example.com"),
            "{markdown}"
        );
        assert!(markdown.contains("First line\nSecond line"), "{markdown}");
    }

    #[test]
    fn unfolds_continuation_lines() {
        let data = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:A very long\r\n  summary\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let calendar = parse(data.as_bytes()).unwrap();
        assert_eq!(
            calendar.components[0].text("SUMMARY").unwrap(),
            "A very long summary"
        );
    }

    #[test]
    fn reads_a_todo_with_a_due_date() {
        let data = "BEGIN:VCALENDAR\nBEGIN:VTODO\nSUMMARY:Write it\nDUE;VALUE=DATE:20261211\nSTATUS:NEEDS-ACTION\nEND:VTODO\nEND:VCALENDAR\n";
        let markdown = to_markdown(data.as_bytes()).unwrap();
        assert!(markdown.contains("## Task: Write it"), "{markdown}");
        assert!(markdown.contains("**Due:** 20261211"), "{markdown}");
        assert!(markdown.contains("**Status:** NEEDS-ACTION"), "{markdown}");
    }

    #[test]
    fn reads_two_events_and_a_reminder() {
        let data = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:One\nEND:VEVENT\nBEGIN:VEVENT\nSUMMARY:Two\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT15M\nEND:VALARM\nEND:VEVENT\nEND:VCALENDAR\n";
        let markdown = to_markdown(data.as_bytes()).unwrap();
        assert!(markdown.contains("## Event: One"));
        assert!(markdown.contains("## Event: Two"));
        assert!(
            markdown.contains("**Reminder:** DISPLAY -PT15M"),
            "{markdown}"
        );
    }

    #[test]
    fn reads_the_calendar_name_as_the_title() {
        let data = "BEGIN:VCALENDAR\nX-WR-CALNAME:Work\nBEGIN:VEVENT\nSUMMARY:One\nEND:VEVENT\nEND:VCALENDAR\n";
        let markdown = to_markdown(data.as_bytes()).unwrap();
        assert!(markdown.starts_with("# Work\n"), "{markdown}");
    }

    #[test]
    fn rejects_garbage_and_unbalanced_components() {
        assert!(parse(b"hello").is_err());
        assert!(parse(b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nEND:VCALENDAR\n").is_err());
        assert!(parse(b"BEGIN:VCALENDAR\nEND:VTODO\n").is_err());
        assert!(parse(b"BEGIN:VCALENDAR\n").is_err());
    }

    #[test]
    fn a_quoted_parameter_may_hold_a_semicolon_and_a_colon() {
        let data = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:x\nATTENDEE;CN=\"Doe; John\":mailto:j@example.com\nEND:VEVENT\nEND:VCALENDAR\n";
        let calendar = parse(data.as_bytes()).unwrap();
        let attendee = &calendar.components[0].properties[1];
        assert_eq!(attendee.name, "ATTENDEE");
        assert_eq!(
            attendee.params[0],
            ("CN".to_string(), "Doe; John".to_string())
        );
        assert_eq!(attendee.value, "mailto:j@example.com");
    }

    #[test]
    fn mutated_and_random_input_never_panics() {
        let valid = EVENT.as_bytes();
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
