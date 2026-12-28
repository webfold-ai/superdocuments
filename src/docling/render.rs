//! Model-free renders of the typed document: YAML, plain text, WebVTT, LaTeX
//! and per-page HTML.
//!
//! Every render is a pure function of the [`DoclingDocument`]: no I/O, no
//! parsing, no network. They follow the pattern of `crate::mdwrite` (a writer
//! over the typed tree) and share one depth-first walk of the body in reading
//! order ([`walk`]).
//!
//! What each render carries, and what it drops, is recorded in `docs/FORMATS.md`
//! under "Output formats (the DoclingDocument renders)".

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::Value;

use crate::docling::types::{DoclingDocument, PictureItem, TableItem};

// ── The shared walk ────────────────────────────────────────────────────────

/// One node of the typed document, resolved by reference.
pub(crate) enum Node<'a> {
    Text(&'a Value),
    Group(&'a Value),
    Table(&'a TableItem),
    Picture(&'a PictureItem),
}

/// Callbacks for a reading-order walk of the body. Every method has an empty
/// default, so a renderer overrides only the events it writes.
pub(crate) trait Visitor {
    fn enter_list(&mut self, _ordered: bool, _depth: usize) {}
    fn leave_list(&mut self, _ordered: bool, _depth: usize) {}
    fn enter_group(&mut self, _group: &Value, _depth: usize) {}
    fn leave_group(&mut self, _group: &Value, _depth: usize) {}
    fn text(&mut self, _item: &Value, _depth: usize) {}
    fn leave_text(&mut self, _item: &Value, _depth: usize) {}
    fn table(&mut self, _item: &TableItem) {}
    fn picture(&mut self, _item: &PictureItem) {}
    fn leave_picture(&mut self, _item: &PictureItem) {}
}

/// Walk the body in reading order (depth first, children after their parent).
pub(crate) fn walk(doc: &DoclingDocument, visitor: &mut impl Visitor) {
    let roots = match &doc.body {
        Some(body) => body
            .children
            .as_ref()
            .map(|children| children.iter().map(|c| c.ref_.clone()).collect())
            .unwrap_or_default(),
        None => Vec::new(),
    };
    walk_refs(doc, &roots, 0, visitor);
}

fn walk_refs(
    doc: &DoclingDocument,
    references: &[String],
    depth: usize,
    visitor: &mut impl Visitor,
) {
    for reference in references {
        match resolve(doc, reference) {
            Some(Node::Group(group)) => {
                let label = string_field(group, "label").unwrap_or("");
                if label == "list" || label == "ordered_list" {
                    let ordered = label == "ordered_list";
                    visitor.enter_list(ordered, depth);
                    walk_refs(doc, &children_of(doc, reference), depth + 1, visitor);
                    visitor.leave_list(ordered, depth);
                } else {
                    visitor.enter_group(group, depth);
                    walk_refs(doc, &children_of(doc, reference), depth, visitor);
                    visitor.leave_group(group, depth);
                }
            }
            Some(Node::Text(item)) => {
                visitor.text(item, depth);
                // Inline groups hold the runs of a rich text item; `rich_text`
                // reads them, so walking them again would duplicate the text.
                let children: Vec<String> = children_of(doc, reference)
                    .into_iter()
                    .filter(|child| !is_inline_group(doc, child))
                    .collect();
                walk_refs(doc, &children, depth, visitor);
                visitor.leave_text(item, depth);
            }
            Some(Node::Table(item)) => {
                visitor.table(item);
                walk_refs(doc, &typed_children(&item.children), depth, visitor);
            }
            Some(Node::Picture(item)) => {
                visitor.picture(item);
                walk_refs(doc, &typed_children(&item.children), depth, visitor);
                visitor.leave_picture(item);
            }
            None => {}
        }
    }
}

fn typed_children(children: &Option<Vec<crate::docling::types::RefItem>>) -> Vec<String> {
    children
        .as_ref()
        .map(|children| children.iter().map(|c| c.ref_.clone()).collect())
        .unwrap_or_default()
}

/// Resolve a `#/texts/N`, `#/groups/N`, `#/tables/N` or `#/pictures/N` reference.
pub(crate) fn resolve<'a>(doc: &'a DoclingDocument, reference: &str) -> Option<Node<'a>> {
    let rest = reference.strip_prefix("#/")?;
    let (kind, index) = rest.split_once('/')?;
    let index: usize = index.parse().ok()?;
    match kind {
        "texts" => doc.texts.as_ref()?.get(index).map(Node::Text),
        "groups" => doc.groups.as_ref()?.get(index).map(Node::Group),
        "tables" => doc.tables.as_ref()?.get(index).map(Node::Table),
        "pictures" => doc.pictures.as_ref()?.get(index).map(Node::Picture),
        _ => None,
    }
}

/// The `children` references of a text or group item.
pub(crate) fn children_of(doc: &DoclingDocument, reference: &str) -> Vec<String> {
    let value = match resolve(doc, reference) {
        Some(Node::Text(item)) | Some(Node::Group(item)) => Some(item),
        Some(Node::Table(item)) => return typed_children(&item.children),
        Some(Node::Picture(item)) => return typed_children(&item.children),
        None => None,
    };
    value
        .and_then(|value| value.get("children"))
        .and_then(Value::as_array)
        .map(|children| {
            children
                .iter()
                .filter_map(|child| child.get("$ref").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn is_inline_group(doc: &DoclingDocument, reference: &str) -> bool {
    matches!(resolve(doc, reference), Some(Node::Group(g)) if string_field(g, "label") == Some("inline"))
}

fn string_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// The text of a text item, with the runs of any inline-group children.
pub(crate) fn rich_text(doc: &DoclingDocument, item: &Value) -> String {
    let mut text = string_field(item, "text").unwrap_or("").to_string();
    for child in children_of(doc, string_field(item, "self_ref").unwrap_or("")) {
        match resolve(doc, &child) {
            Some(Node::Group(group)) if string_field(group, "label") == Some("inline") => {
                for run in children_of(doc, &child) {
                    if let Some(Node::Text(run)) = resolve(doc, &run) {
                        text.push_str(string_field(run, "text").unwrap_or(""));
                    }
                }
            }
            _ => {}
        }
    }
    text
}

fn label_of(item: &Value) -> &str {
    string_field(item, "label").unwrap_or("text")
}

fn heading_level(item: &Value) -> u32 {
    item.get("level")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, 6) as u32
}

/// The page numbers an item's provenance names, in order, deduplicated.
pub(crate) fn page_numbers(item: &Value) -> Vec<i64> {
    let mut pages: Vec<i64> = Vec::new();
    if let Some(prov) = item.get("prov").and_then(Value::as_array) {
        for entry in prov {
            if let Some(page) = entry.get("page_no").and_then(Value::as_i64) {
                if !pages.contains(&page) {
                    pages.push(page);
                }
            }
        }
    }
    pages
}

fn table_page_numbers(item: &TableItem) -> Vec<i64> {
    let mut pages = Vec::new();
    for prov in item.prov.iter().flatten() {
        if !pages.contains(&prov.page_no) {
            pages.push(prov.page_no);
        }
    }
    pages
}

/// A table as a grid of rows: each cell placed at its start column, spans left
/// as empty cells, missing cells empty.
pub(crate) fn table_grid(item: &TableItem) -> Vec<Vec<String>> {
    let index = match super::table_index::TableIndex::new(&item.data) {
        Ok(index) => index,
        Err(_) => return vec![vec!["[Invalid table topology]".into()]],
    };
    let (rows, cols) = index.dimensions();
    let mut grid = vec![vec![String::new(); cols]; rows];
    for cell in index.cells() {
        grid[cell.row][cell.col] = cell.text().to_string();
    }
    grid
}

/// The number of leading rows whose cells are marked as column headers.
fn table_header_rows(item: &TableItem) -> usize {
    item.data
        .table_cells
        .iter()
        .flatten()
        .filter(|c| c.get("column_header").and_then(Value::as_bool) == Some(true))
        .filter_map(|c| c.get("start_row_offset_idx").and_then(Value::as_i64))
        .max()
        .map(|row| row as usize + 1)
        .unwrap_or(0)
}

// ── YAML ──────────────────────────────────────────────────────────────────

/// The document as block-style YAML.
///
/// The content is the JSON document's: the same value `export_to_dict` returns,
/// written as YAML rather than JSON. Docling's YAML output is exactly
/// `yaml.dump(doc.export_to_dict())`, so this matches it in content, not only
/// in spirit. It is a purpose-built emitter over `serde_json::Value` rather
/// than a `serde_yaml` transcode: `serde_yaml` is deprecated and unmaintained,
/// and a new dependency would churn the lock for one render.
pub fn yaml_of(value: &Value) -> String {
    let mut out = String::new();
    yaml_value(value, 0, &mut out, false);
    out
}

fn yaml_value(value: &Value, indent: usize, out: &mut String, inline: bool) {
    match value {
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}\n");
                return;
            }
            let mut first = true;
            for (key, value) in map {
                if inline && first {
                    first = false;
                } else {
                    push_indent(indent, out);
                }
                out.push_str(&yaml_scalar(key));
                out.push(':');
                yaml_child(value, indent + 2, out);
            }
        }
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]\n");
                return;
            }
            for item in items {
                push_indent(indent, out);
                match item {
                    Value::Object(map) if !map.is_empty() => {
                        out.push_str("-\n");
                        yaml_value(item, indent + 2, out, false);
                    }
                    Value::Array(list) if !list.is_empty() => {
                        out.push_str("-\n");
                        yaml_value(item, indent + 2, out, false);
                    }
                    other => {
                        out.push_str("- ");
                        yaml_scalar_line(other, out);
                    }
                }
            }
        }
        other => {
            push_indent(indent, out);
            yaml_scalar_line(other, out);
        }
    }
}

/// The value after a `key:`.
fn yaml_child(value: &Value, indent: usize, out: &mut String) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            out.push('\n');
            yaml_value(value, indent, out, false);
        }
        Value::Array(items) if !items.is_empty() => {
            out.push('\n');
            yaml_value(value, indent, out, false);
        }
        other => {
            out.push(' ');
            yaml_scalar_line(other, out);
        }
    }
}

fn yaml_scalar_line(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null\n"),
        Value::Bool(flag) => {
            let _ = writeln!(out, "{flag}");
        }
        Value::Number(number) => {
            let _ = writeln!(out, "{number}");
        }
        Value::String(text) => {
            let _ = writeln!(out, "{}", yaml_scalar(text));
        }
        Value::Object(_) => out.push_str("{}\n"),
        Value::Array(_) => out.push_str("[]\n"),
    }
}

fn push_indent(indent: usize, out: &mut String) {
    for _ in 0..indent {
        out.push(' ');
    }
}

/// A string as a YAML scalar: plain where that is unambiguous, else a
/// double-quoted scalar with escapes.
pub fn yaml_scalar(text: &str) -> String {
    if plain_safe(text) {
        return text.to_string();
    }
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn plain_safe(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '-' | '?'
                        | ':'
                        | ','
                        | '['
                        | ']'
                        | '{'
                        | '}'
                        | '#'
                        | '&'
                        | '*'
                        | '!'
                        | '|'
                        | '>'
                        | '\''
                        | '"'
                        | '%'
                        | '@'
                        | '`'
                )
        })
        && !text.ends_with(|c: char| c.is_whitespace() || c == ':')
        && !text.contains(": ")
        && !text.contains(" #")
        && !text.contains('\n')
        && !text.contains('\t')
        && !text.chars().any(char::is_control)
        && !matches!(
            text.to_ascii_lowercase().as_str(),
            "null" | "true" | "false" | "yes" | "no" | "on" | "off" | "~"
        )
        && text.parse::<f64>().is_err()
}

// ── Plain text ────────────────────────────────────────────────────────────

/// The body as plain text in reading order: no Markdown decoration, headings
/// and paragraphs separated by blank lines, list items with their marker,
/// table rows with cells joined by ` | `.
pub fn text_of(doc: &DoclingDocument) -> String {
    let mut visitor = TextVisitor {
        doc,
        depth: 0,
        out: String::new(),
    };
    walk(doc, &mut visitor);
    let mut out = visitor.out;
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

struct TextVisitor<'a> {
    doc: &'a DoclingDocument,
    depth: usize,
    out: String,
}

impl TextVisitor<'_> {
    fn block(&mut self, text: &str) {
        let text = text.trim_end();
        if text.is_empty() {
            return;
        }
        self.out.push_str(text);
        self.out.push_str("\n\n");
    }
}

impl Visitor for TextVisitor<'_> {
    fn enter_list(&mut self, _ordered: bool, _depth: usize) {
        self.depth += 1;
    }

    fn leave_list(&mut self, _ordered: bool, _depth: usize) {
        self.depth = self.depth.saturating_sub(1);
        if self.depth == 0 {
            self.out.push('\n');
        }
    }

    fn text(&mut self, item: &Value, _depth: usize) {
        let text = rich_text(self.doc, item);
        if self.depth > 0 {
            let marker = if item.get("enumerated").and_then(Value::as_bool) == Some(true) {
                string_field(item, "marker")
                    .map(str::to_string)
                    .unwrap_or_else(|| "1.".to_string())
            } else {
                "-".to_string()
            };
            let indent = "  ".repeat(self.depth.saturating_sub(1));
            let _ = writeln!(self.out, "{indent}{marker} {}", text.trim_end());
        } else {
            self.block(&text);
        }
    }

    fn table(&mut self, item: &TableItem) {
        let grid = table_grid(item);
        if grid.is_empty() {
            return;
        }
        let rows: Vec<String> = grid
            .iter()
            .map(|row| row.join(" | ").trim_end().to_string())
            .collect();
        self.block(&rows.join("\n"));
    }
}

// ── WebVTT ────────────────────────────────────────────────────────────────

/// One WebVTT cue setting: its name and its value, as the timing line wrote
/// them (`position`, `10%`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VttCueSetting {
    pub name: String,
    pub value: String,
}

/// A WebVTT cue settings list, in the order it was written.
///
/// The WebVTT grammar defines `vertical`, `line`, `position`, `size`, `align`
/// and `region`, and allows any other name/value pair. Every setting is kept
/// as an ordered name/value pair, so none is dropped and the render writes the
/// same list back; the named settings are reachable by accessor. The typed
/// document carries this beside a cue's text and times, on the cue's track
/// source (the DoclingDocument contract has no field for it).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct VttCueSettings {
    settings: Vec<VttCueSetting>,
}

impl VttCueSettings {
    /// Parse a cue settings list (`align:start position:10%`).
    pub fn parse(list: &str) -> Self {
        VttCueSettings {
            settings: list
                .split_whitespace()
                .filter_map(|token| {
                    let (name, value) = token.split_once(':')?;
                    (!name.is_empty() && !value.is_empty()).then(|| VttCueSetting {
                        name: name.to_string(),
                        value: value.to_string(),
                    })
                })
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.settings.is_empty()
    }

    /// The settings in the order they were written.
    pub fn iter(&self) -> impl Iterator<Item = &VttCueSetting> {
        self.settings.iter()
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.settings
            .iter()
            .find(|setting| setting.name == name)
            .map(|setting| setting.value.as_str())
    }

    pub fn vertical(&self) -> Option<&str> {
        self.value("vertical")
    }

    pub fn line(&self) -> Option<&str> {
        self.value("line")
    }

    pub fn position(&self) -> Option<&str> {
        self.value("position")
    }

    pub fn size(&self) -> Option<&str> {
        self.value("size")
    }

    pub fn align(&self) -> Option<&str> {
        self.value("align")
    }

    pub fn region(&self) -> Option<&str> {
        self.value("region")
    }
}

impl std::fmt::Display for VttCueSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, setting) in self.settings.iter().enumerate() {
            if index > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{}:{}", setting.name, setting.value)?;
        }
        Ok(())
    }
}

/// The document as WebVTT.
///
/// A cue is a text item that carries a track source with both times (the
/// `source` field of the DoclingDocument contract). A document with no time
/// structure yields the `WEBVTT` header and no cues: the format has nowhere to
/// put untimed text, and inventing timings would be a lie.
pub fn vtt_of(doc: &DoclingDocument) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for item in doc.texts.iter().flatten() {
        let Some(source) = item
            .get("source")
            .and_then(Value::as_array)
            .and_then(|sources| sources.first())
        else {
            continue;
        };
        let (Some(start), Some(end)) = (
            source.get("start_time").and_then(Value::as_f64),
            source.get("end_time").and_then(Value::as_f64),
        ) else {
            continue;
        };
        let text = string_field(item, "text").unwrap_or("");
        if text.trim().is_empty() {
            continue;
        }
        let settings = source
            .get("settings")
            .and_then(|value| serde_json::from_value::<VttCueSettings>(value.clone()).ok())
            .unwrap_or_default();
        let end = if end > start { end } else { start + 0.001 };
        if let Some(identifier) = source.get("identifier").and_then(Value::as_str) {
            if !identifier.trim().is_empty() {
                let _ = writeln!(out, "{}", identifier.replace('\n', " "));
            }
        }
        if settings.is_empty() {
            let _ = writeln!(out, "{} --> {}", vtt_timestamp(start), vtt_timestamp(end));
        } else {
            let _ = writeln!(
                out,
                "{} --> {} {}",
                vtt_timestamp(start),
                vtt_timestamp(end),
                settings
            );
        }
        for line in text.lines() {
            // `-->` inside cue text is not representable in WebVTT: the parser
            // would read it as a timing line. A zero-width space keeps the text
            // visible and the file parseable; docs/FORMATS.md names the loss.
            out.push_str(&line.replace("-->", "--\u{200b}>"));
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

/// `HH:MM:SS.mmm`, the timestamp WebVTT requires.
pub fn vtt_timestamp(seconds: f64) -> String {
    let total_ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let m = (total_s / 60) % 60;
    let h = total_s / 3600;
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}

/// Seconds from a WebVTT timestamp as written (`HH:MM:SS.mmm` or `MM:SS.mmm`).
pub fn parse_vtt_timestamp(text: &str) -> Option<f64> {
    let text = text.trim();
    let (clock, millis) = text.split_once('.')?;
    let millis: u32 = millis.parse().ok()?;
    let parts: Vec<&str> = clock.split(':').collect();
    let (h, m, s) = match parts.as_slice() {
        [h, m, s] => (
            h.parse::<u64>().ok()?,
            m.parse::<u64>().ok()?,
            s.parse::<u64>().ok()?,
        ),
        [m, s] => (0, m.parse::<u64>().ok()?, s.parse::<u64>().ok()?),
        _ => return None,
    };
    Some((h * 3600 + m * 60 + s) as f64 + f64::from(millis) / 1000.0)
}

// ── LaTeX ────────────────────────────────────────────────────────────────

/// The body as LaTeX source: sections from headings, `itemize`/`enumerate`
/// lists, `tabular` tables, `verbatim` code and display math for formulas.
pub fn latex_of(doc: &DoclingDocument) -> String {
    let mut visitor = LatexVisitor {
        doc,
        depth: 0,
        out: String::new(),
    };
    walk(doc, &mut visitor);
    let mut out = visitor.out;
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

struct LatexVisitor<'a> {
    doc: &'a DoclingDocument,
    depth: usize,
    out: String,
}

impl LatexVisitor<'_> {
    fn block(&mut self, text: &str) {
        let text = text.trim_end();
        if text.is_empty() {
            return;
        }
        self.out.push_str(text);
        self.out.push_str("\n\n");
    }
}

impl Visitor for LatexVisitor<'_> {
    fn enter_list(&mut self, ordered: bool, _depth: usize) {
        let env = if ordered { "enumerate" } else { "itemize" };
        let _ = writeln!(self.out, "\\begin{{{env}}}");
        self.depth += 1;
    }

    fn leave_list(&mut self, ordered: bool, _depth: usize) {
        let env = if ordered { "enumerate" } else { "itemize" };
        let _ = writeln!(self.out, "\\end{{{env}}}");
        self.depth = self.depth.saturating_sub(1);
        if self.depth == 0 {
            self.out.push('\n');
        }
    }

    fn text(&mut self, item: &Value, _depth: usize) {
        let text = rich_text(self.doc, item);
        let label = label_of(item);
        if self.depth > 0 {
            let _ = writeln!(self.out, "\\item {}", latex_escape(text.trim_end()));
            return;
        }
        match label {
            "section_header" => {
                let level = heading_level(item);
                let command = match level {
                    1 => "section",
                    2 => "subsection",
                    3 => "subsubsection",
                    4 => "paragraph",
                    _ => "subparagraph",
                };
                let _ = writeln!(self.out, "\\{command}{{{}}}", latex_escape(text.trim()));
                self.out.push('\n');
            }
            "formula" => self.block(&format!("\\[{}\\]", text.trim())),
            "code" => {
                let _ = writeln!(self.out, "\\begin{{verbatim}}");
                self.out.push_str(text.trim_end_matches('\n'));
                let _ = writeln!(self.out, "\n\\end{{verbatim}}");
                self.out.push('\n');
            }
            "caption" => self.block(&format!("\\emph{{{}}}", latex_escape(text.trim()))),
            _ => self.block(&latex_escape(text.trim_end())),
        }
    }

    fn table(&mut self, item: &TableItem) {
        let grid = table_grid(item);
        if grid.is_empty() {
            return;
        }
        let columns = grid.iter().map(Vec::len).max().unwrap_or(0).max(1);
        let spec = "l".repeat(columns);
        let _ = writeln!(self.out, "\\begin{{tabular}}{{{spec}}}");
        let _ = writeln!(self.out, "\\hline");
        for row in &grid {
            let cells: Vec<String> = row.iter().map(|cell| latex_escape(cell.trim())).collect();
            let _ = writeln!(self.out, "{} \\\\", cells.join(" & "));
            let _ = writeln!(self.out, "\\hline");
        }
        let _ = writeln!(self.out, "\\end{{tabular}}");
        self.out.push('\n');
    }
}

/// Escape LaTeX's special characters in running text.
pub fn latex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '$' => out.push_str("\\$"),
            '&' => out.push_str("\\&"),
            '#' => out.push_str("\\#"),
            '^' => out.push_str("\\textasciicircum{}"),
            '_' => out.push_str("\\_"),
            '~' => out.push_str("\\textasciitilde{}"),
            '%' => out.push_str("\\%"),
            c => out.push(c),
        }
    }
    out
}

// ── HTML, split by page ───────────────────────────────────────────────────

/// One page's HTML document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlPage {
    /// The page number from provenance, or `None` for a document with no pages.
    pub page_no: Option<i64>,
    /// A complete HTML document for that page.
    pub html: String,
}

/// The bytes of one page's image, from whatever renders pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageImage {
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

/// The composition point for the page-image half of `html_split_page`: the
/// page rasteriser of a later lane implements this and the HTML renderer calls
/// it. The HTML half is complete without it.
pub trait PageImageSource {
    fn page_image(&self, page_no: i64) -> Option<PageImage>;
}

/// A source that has no page images: the renderer writes a placeholder.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoPageImages;

impl PageImageSource for NoPageImages {
    fn page_image(&self, _page_no: i64) -> Option<PageImage> {
        None
    }
}

/// One HTML document per page: the page's extracted content as semantic HTML,
/// with the page image beside it when a [`PageImageSource`] provides the bytes.
/// A document with no page provenance is one page with `page_no: None`.
pub fn html_split_page(doc: &DoclingDocument) -> Vec<HtmlPage> {
    html_split_page_with(doc, &NoPageImages)
}

/// [`html_split_page`] with a page-image source.
pub fn html_split_page_with(doc: &DoclingDocument, images: &dyn PageImageSource) -> Vec<HtmlPage> {
    let mut visitor = HtmlVisitor {
        doc,
        content: BTreeMap::new(),
        current_page: None,
        depth: 0,
    };
    walk(doc, &mut visitor);
    let mut pages = visitor.content;
    if pages.is_empty() {
        pages.insert(None, String::new());
    }
    let title = html_escape(&doc.name);
    pages
        .into_iter()
        .map(|(page_no, content)| HtmlPage {
            page_no,
            html: page_document(&title, page_no, &content, images),
        })
        .collect()
}

struct HtmlVisitor<'a> {
    doc: &'a DoclingDocument,
    content: BTreeMap<Option<i64>, String>,
    current_page: Option<i64>,
    depth: usize,
}

impl HtmlVisitor<'_> {
    fn page_for(&mut self, pages: Vec<i64>) {
        if let Some(page) = pages.first() {
            self.current_page = Some(*page);
        }
    }

    fn slot(&mut self) -> &mut String {
        let page = self.current_page;
        self.content.entry(page).or_default()
    }
}

impl Visitor for HtmlVisitor<'_> {
    fn enter_list(&mut self, ordered: bool, _depth: usize) {
        let tag = if ordered { "ol" } else { "ul" };
        let _ = writeln!(self.slot(), "<{tag}>");
    }

    fn leave_list(&mut self, ordered: bool, _depth: usize) {
        let tag = if ordered { "ol" } else { "ul" };
        let _ = writeln!(self.slot(), "</{tag}>");
    }

    fn text(&mut self, item: &Value, _depth: usize) {
        self.page_for(page_numbers(item));
        let text = rich_text(self.doc, item);
        let escaped = html_escape(text.trim_end());
        let label = label_of(item).to_string();
        let depth = self.depth;
        if depth > 0 {
            let _ = write!(self.slot(), "<li>{escaped}");
            return;
        }
        let slot = self.slot();
        match label.as_str() {
            "section_header" => {
                let level = heading_level(item);
                let _ = writeln!(slot, "<h{level}>{escaped}</h{level}>");
            }
            "title" => {
                let _ = writeln!(slot, "<h1 class=\"title\">{escaped}</h1>");
            }
            "code" => {
                let language = string_field(item, "code_language")
                    .map(|l| format!(" class=\"language-{}\"", html_escape(l)))
                    .unwrap_or_default();
                let _ = writeln!(
                    slot,
                    "<pre><code{language}>{}</code></pre>",
                    html_escape(&text)
                );
            }
            "formula" => {
                let _ = writeln!(slot, "<div class=\"formula\">{escaped}</div>");
            }
            "caption" => {
                let _ = writeln!(slot, "<p class=\"caption\">{escaped}</p>");
            }
            "footnote" => {
                let _ = writeln!(slot, "<aside class=\"footnote\">{escaped}</aside>");
            }
            "page_header" => {
                let _ = writeln!(slot, "<header class=\"page-header\">{escaped}</header>");
            }
            "page_footer" => {
                let _ = writeln!(slot, "<footer class=\"page-footer\">{escaped}</footer>");
            }
            "list_item" => {
                let _ = writeln!(slot, "<p class=\"list-item\">{escaped}</p>");
            }
            other => {
                let _ = writeln!(slot, "<p class=\"{}\">{escaped}</p>", html_escape(other));
            }
        }
    }

    fn leave_text(&mut self, _item: &Value, _depth: usize) {
        if self.depth > 0 {
            let _ = writeln!(self.slot(), "</li>");
        }
    }

    fn table(&mut self, item: &TableItem) {
        self.page_for(table_page_numbers(item));
        let index = match super::table_index::TableIndex::new(&item.data) {
            Ok(index) => index,
            Err(_) => {
                let _ = writeln!(self.slot(), "<p>[Invalid table topology]</p>");
                return;
            }
        };
        let header_rows = table_header_rows(item);
        let slot = self.slot();
        let (rows, cols) = index.dimensions();
        let _ = writeln!(slot, "<table>");
        for row in 0..rows {
            let tag = if row < header_rows { "th" } else { "td" };
            let _ = write!(slot, "<tr>");
            let mut col = 0;
            while col < cols {
                if let Some(owner) = index.owner(row, col) {
                    let cell = index.cells()[owner];
                    if row == cell.row && col == cell.col {
                        let _ = write!(slot, "<{tag}");
                        if cell.end_row - cell.row > 1 {
                            let _ = write!(slot, " rowspan=\"{}\"", cell.end_row - cell.row);
                        }
                        if cell.end_col - cell.col > 1 {
                            let _ = write!(slot, " colspan=\"{}\"", cell.end_col - cell.col);
                        }
                        let _ = write!(slot, ">{}</{tag}>", html_escape(cell.text()));
                    }
                    col = cell.end_col;
                } else {
                    let _ = write!(slot, "<{tag}></{tag}>");
                    col += 1;
                }
            }
            let _ = writeln!(slot, "</tr>");
        }
        let _ = writeln!(slot, "</table>");
    }

    fn picture(&mut self, item: &PictureItem) {
        let mut pages = Vec::new();
        for prov in item.prov.iter().flatten() {
            if !pages.contains(&prov.page_no) {
                pages.push(prov.page_no);
            }
        }
        self.page_for(pages);
        let _ = writeln!(self.slot(), "<figure>");
    }

    fn leave_picture(&mut self, _item: &PictureItem) {
        let _ = writeln!(self.slot(), "</figure>");
    }
}

fn page_document(
    title: &str,
    page_no: Option<i64>,
    content: &str,
    images: &dyn PageImageSource,
) -> String {
    let mut page =
        String::from("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
    let _ = writeln!(
        page,
        "<title>{title} - page {}</title>",
        page_no.map(|p| p.to_string()).unwrap_or_else(|| "1".into())
    );
    page.push_str("<style>\nbody { font-family: system-ui, sans-serif; margin: 2rem; }\n.page { max-width: 60rem; }\n.page-image img { max-width: 100%; }\ntable { border-collapse: collapse; }\ntd, th { border: 1px solid #999; padding: 0.2rem 0.5rem; }\n</style>\n</head>\n<body>\n");
    let _ = writeln!(
        page,
        "<article class=\"page\"{}>",
        page_no
            .map(|p| format!(" data-page-no=\"{p}\""))
            .unwrap_or_default()
    );
    page.push_str("<figure class=\"page-image\">");
    match page_no.and_then(|page_no| images.page_image(page_no)) {
        Some(image) => {
            let _ = write!(
                page,
                "<img src=\"data:{};base64,{}\" alt=\"page {}\">",
                html_escape(&image.mime_type),
                base64(&image.bytes),
                page_no.unwrap_or(1)
            );
        }
        None => {
            page.push_str("<figcaption class=\"page-image-unavailable\">page image not available (no rasteriser in this build)</figcaption>");
        }
    }
    page.push_str("</figure>\n");
    page.push_str("<div class=\"page-content\">\n");
    page.push_str(content);
    page.push_str("</div>\n</article>\n</body>\n</html>\n");
    page
}

/// HTML-escape text (`&`, `<`, `>`, `"`, `'`).
pub fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Standard base64 with padding, for a data URI.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

// ── The DoclingDocument entry points ─────────────────────────────────────

impl DoclingDocument {
    /// Block-style YAML of the document, the same content as [`Self::to_json`].
    pub fn export_to_yaml(&self) -> String {
        yaml_of(&self.export_to_dict())
    }

    /// Plain text in reading order; see [`text_of`].
    pub fn export_to_text(&self) -> String {
        text_of(self)
    }

    /// WebVTT with one cue per timed text item; see [`vtt_of`].
    pub fn export_to_vtt(&self) -> String {
        vtt_of(self)
    }

    /// LaTeX source; see [`latex_of`].
    pub fn export_to_latex(&self) -> String {
        latex_of(self)
    }

    /// One HTML document per page; see [`html_split_page`].
    pub fn export_to_html_split_page(&self) -> Vec<HtmlPage> {
        html_split_page(self)
    }

    /// One HTML document per page, with page images from `images`.
    pub fn export_to_html_split_page_with(&self, images: &dyn PageImageSource) -> Vec<HtmlPage> {
        html_split_page_with(self, images)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // ── A YAML subset reader, for the round-trip test only ──

    fn parse_yaml_subset(text: &str) -> Value {
        let lines: Vec<(usize, &str)> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let indent = line.len() - line.trim_start_matches(' ').len();
                (indent, line.trim_start())
            })
            .collect();
        let mut index = 0;
        parse_yaml_block(&lines, &mut index, 0)
    }

    fn parse_yaml_block(lines: &[(usize, &str)], index: &mut usize, indent: usize) -> Value {
        if *index >= lines.len() {
            return Value::Null;
        }
        let sequence = lines[*index].1 == "-" || lines[*index].1.starts_with("- ");
        if sequence {
            let mut items = Vec::new();
            while *index < lines.len() && lines[*index].0 == indent {
                let content = lines[*index].1;
                if content == "-" {
                    *index += 1;
                    items.push(parse_yaml_block(lines, index, indent + 2));
                } else if let Some(rest) = content.strip_prefix("- ") {
                    *index += 1;
                    items.push(parse_yaml_scalar(rest));
                } else {
                    break;
                }
            }
            Value::Array(items)
        } else {
            let mut map = serde_json::Map::new();
            while *index < lines.len() && lines[*index].0 == indent {
                let content = lines[*index].1;
                let (key, rest) = content
                    .split_once(':')
                    .unwrap_or_else(|| panic!("not a mapping line: {content:?}"));
                let key = parse_yaml_key(key.trim());
                *index += 1;
                if rest.trim().is_empty() {
                    if *index < lines.len() && lines[*index].0 > indent {
                        let child = parse_yaml_block(lines, index, lines[*index].0);
                        map.insert(key, child);
                    } else {
                        map.insert(key, Value::Null);
                    }
                } else {
                    map.insert(key, parse_yaml_scalar(rest.trim()));
                }
            }
            Value::Object(map)
        }
    }

    fn parse_yaml_key(text: &str) -> String {
        match parse_yaml_scalar(text) {
            Value::String(s) => s,
            other => other.to_string(),
        }
    }

    fn parse_yaml_scalar(text: &str) -> Value {
        if text.starts_with('"') && text.ends_with('"') && text.len() >= 2 {
            let inner = &text[1..text.len() - 1];
            let mut out = String::new();
            let mut chars = inner.chars();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => match chars.next() {
                        Some('"') => out.push('"'),
                        Some('\\') => out.push('\\'),
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some('r') => out.push('\r'),
                        Some(other) => {
                            out.push('\\');
                            out.push(other);
                        }
                        None => out.push('\\'),
                    },
                    c => out.push(c),
                }
            }
            Value::String(out)
        } else if text == "null" {
            Value::Null
        } else if text == "true" {
            Value::Bool(true)
        } else if text == "false" {
            Value::Bool(false)
        } else if text == "{}" {
            Value::Object(serde_json::Map::new())
        } else if text == "[]" {
            Value::Array(Vec::new())
        } else if let Ok(number) = serde_json::from_str::<Value>(text) {
            if number.is_number() {
                number
            } else {
                Value::String(text.to_string())
            }
        } else {
            Value::String(text.to_string())
        }
    }

    #[test]
    fn yaml_round_trips_the_json_value() {
        let value = json!({
            "name": "probe",
            "version": "1.13.0",
            "body": {"self_ref": "#/body", "children": [{"$ref": "#/texts/0"}], "content_layer": "body"},
            "texts": [
                {"self_ref": "#/texts/0", "label": "section_header", "text": "A title", "level": 1},
                {"self_ref": "#/texts/1", "label": "text", "text": "Line one\nLine two: with a colon", "prov": [{"page_no": 1, "charspan": [0, 3]}]},
            ],
            "empty_map": {},
            "empty_list": [],
            "numbers": [0, -1, 3.5, 1e10],
            "flags": [true, false, null],
            "tricky": ["- starts with a dash", "true", "123", "a # b", "tab\there", "", "unicode ✓"],
        });
        let yaml = yaml_of(&value);
        let parsed = parse_yaml_subset(&yaml);
        assert_eq!(parsed, value, "YAML did not round-trip:\n{yaml}");
    }

    #[test]
    fn yaml_of_the_contract_fixture_round_trips() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("benches/docling-contract/fixtures/docling-probe.json");
        let original: Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let document: DoclingDocument = serde_json::from_value(original.clone()).unwrap();
        let yaml = document.export_to_yaml();
        assert_eq!(parse_yaml_subset(&yaml), document.export_to_dict());
    }

    #[test]
    fn scalar_quoting_rules() {
        assert_eq!(yaml_scalar("plain words"), "plain words");
        assert_eq!(yaml_scalar("123"), "\"123\"");
        assert_eq!(yaml_scalar("true"), "\"true\"");
        assert_eq!(yaml_scalar(""), "\"\"");
        assert_eq!(yaml_scalar("a: b"), "\"a: b\"");
        assert_eq!(yaml_scalar("line\nbreak"), "\"line\\nbreak\"");
        assert_eq!(yaml_scalar("- dash"), "\"- dash\"");
    }

    #[test]
    fn vtt_timestamps_round_trip() {
        assert_eq!(vtt_timestamp(0.0), "00:00:00.000");
        assert_eq!(vtt_timestamp(3661.5), "01:01:01.500");
        assert_eq!(parse_vtt_timestamp("01:01:01.500"), Some(3661.5));
        assert_eq!(parse_vtt_timestamp("01:01.500"), Some(61.5));
        assert_eq!(parse_vtt_timestamp("nope"), None);
    }

    #[test]
    fn latex_escapes_specials() {
        assert_eq!(latex_escape("a & b_c"), "a \\& b\\_c");
        assert_eq!(latex_escape("100%"), "100\\%");
    }

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn html_escapes() {
        assert_eq!(html_escape("<a & \"b\">"), "&lt;a &amp; &quot;b&quot;&gt;");
    }
}
#[cfg(test)]
mod table_topology_tests {
    use super::*;
    use serde_json::json;
    fn document(overlap: bool) -> DoclingDocument {
        let mut values = vec![
            json!({"start_row_offset_idx":0,"end_row_offset_idx":2,"start_col_offset_idx":0,"end_col_offset_idx":2,"row_span":2,"col_span":2,"text":"A & 中"}),
        ];
        values.push(json!({"start_row_offset_idx":1,"end_row_offset_idx":2,"start_col_offset_idx":if overlap {1} else {2},"end_col_offset_idx":3,"text":"B"}));
        serde_json::from_value(json!({"schema_name":"DoclingDocument","version":"1.13.0","name":"fixture","body":{"self_ref":"#/body","children":[{"$ref":"#/tables/0"}]},"tables":[{"self_ref":"#/tables/0","parent":{"$ref":"#/body"},"label":"table","data":{"num_rows":2,"num_cols":3,"table_cells":values}}]})).unwrap()
    }
    #[test]
    fn merged_cell_is_rendered_once_with_spans() {
        let doc = document(false);
        let table = &doc.tables.as_ref().unwrap()[0];
        assert_eq!(
            table_grid(table),
            vec![vec!["A & 中", "", ""], vec!["", "", "B"]]
        );
        let pages = html_split_page(&doc);
        let output = &pages[0].html;
        assert!(output.contains("<td rowspan=\"2\" colspan=\"2\">A &amp; 中</td>"));
        assert_eq!(output.matches("A &amp; 中").count(), 1);
        assert!(!output.contains("[Invalid table topology]"));
        assert!(!crate::docling::labels::validate(&doc)
            .iter()
            .any(|e| e.contains("table cell")));
    }
    #[test]
    fn overlapping_grid_fails_closed() {
        let doc = document(true);
        let table = &doc.tables.as_ref().unwrap()[0];
        assert_eq!(table_grid(table), vec![vec!["[Invalid table topology]"]]);
        let output = &html_split_page(&doc)[0].html;
        assert!(output.contains("[Invalid table topology]"));
        assert!(!output.contains("A &amp; 中"));
        assert!(crate::docling::labels::validate(&doc)
            .iter()
            .any(|e| e.contains("overlapping table cell")));
    }
}
