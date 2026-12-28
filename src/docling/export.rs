//! Export from superdocuments' own document models to the DoclingDocument
//! contract, plus the Doctags linear form and JSON serialisation.
//!
//! Three source models are covered:
//!
//! * [`crate::markdown::MarkdownDocument`] -- every reader's Markdown output
//!   goes through this, so every format superdocuments reads can be exported;
//! * [`crate::ast::Doc`] -- the structured tree of the readers that have one
//!   (HTML, EPUB, ODT);
//! * [`crate::graph::DocumentGraph`] -- the PDF projection, which carries the
//!   page sizes and bounding boxes, so a PDF export has `pages` and `prov`.
//!
//! Office formats and Markdown exports carry no geometry: their `prov` is
//! empty and `pages` has no entries, by construction rather than by accident.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::json;

use crate::docling::sha256;
use crate::docling::types::*;

// ── Origin ───────────────────────────────────────────────────────────────────

/// The `origin` block: who the document is, not what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub filename: String,
    pub mimetype: String,
    /// The low 64 bits of the input's SHA-256; see [`sha256::u64_from_sha256`].
    pub binary_hash: u64,
    pub uri: Option<String>,
}

impl Origin {
    /// Derive an origin from the input bytes. `filename` is a bare file name,
    /// never a path.
    pub fn from_bytes(
        filename: impl Into<String>,
        mimetype: impl Into<String>,
        bytes: &[u8],
    ) -> Self {
        Origin {
            filename: filename.into(),
            mimetype: mimetype.into(),
            binary_hash: sha256::u64_from_sha256(bytes),
            uri: None,
        }
    }

    fn into_document_origin(self) -> DocumentOrigin {
        DocumentOrigin {
            filename: self.filename,
            mimetype: self.mimetype,
            binary_hash: self.binary_hash,
            uri: self.uri,
        }
    }
}

/// The MIME type for a file extension, for formats superdocuments reads.
pub fn mimetype_for_extension(extension: &str) -> &'static str {
    match extension.to_ascii_lowercase().as_str() {
        "pdf" => "application/pdf",
        "docx" | "docm" => {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        }
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "xlsx" | "xlsm" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "odt" => "application/vnd.oasis.opendocument.text",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "epub" => "application/epub+zip",
        "rtf" => "application/rtf",
        "doc" | "dot" => "application/msword",
        "xls" => "application/vnd.ms-excel",
        "xlsb" => "application/vnd.ms-excel.sheet.binary.macroEnabled.12",
        "csv" => "text/csv",
        "html" | "htm" | "xhtml" => "text/html",
        "tex" | "latex" | "ltx" => "application/x-tex",
        "md" | "markdown" => "text/markdown",
        "rst" => "text/plain",
        "bib" | "bibtex" => "text/plain",
        "txt" => "text/plain",
        _ => "application/octet-stream",
    }
}

// ── The builder ─────────────────────────────────────────────────────────────

/// A spec for one text item, so callers do not repeat the twelve optional
/// fields of the generated `TextItem`.
#[derive(Debug, Clone)]
pub struct TextSpec<'a> {
    pub label: &'a str,
    pub text: String,
    pub parent: &'a str,
    pub layer: &'a str,
    pub level: Option<u32>,
    pub enumerated: Option<bool>,
    pub marker: Option<String>,
    pub prov: Vec<ProvenanceItem>,
}

impl<'a> TextSpec<'a> {
    pub fn new(label: &'a str, text: impl Into<String>, parent: &'a str) -> Self {
        TextSpec {
            label,
            text: text.into(),
            parent,
            layer: "body",
            level: None,
            enumerated: None,
            marker: None,
            prov: Vec::new(),
        }
    }

    pub fn level(mut self, level: u32) -> Self {
        self.level = Some(level);
        self
    }

    pub fn enumerated(mut self, enumerated: bool, marker: impl Into<String>) -> Self {
        self.enumerated = Some(enumerated);
        self.marker = Some(marker.into());
        self
    }

    pub fn layer(mut self, layer: &'a str) -> Self {
        self.layer = layer;
        self
    }

    pub fn prov(mut self, prov: Vec<ProvenanceItem>) -> Self {
        self.prov = prov;
        self
    }
}

/// Accumulates items into a `DoclingDocument` while keeping `self_ref`,
/// `parent` and `children` consistent.
#[derive(Debug, Clone)]
pub struct Builder {
    doc: DoclingDocument,
    pages: BTreeMap<String, PageItem>,
}

impl Builder {
    pub fn new(name: impl Into<String>) -> Self {
        let body = GroupItem {
            self_ref: "#/body".into(),
            children: Some(Vec::new()),
            content_layer: Some("body".into()),
            name: Some("_root_".into()),
            label: Some("unspecified".into()),
            ..Default::default()
        };
        let furniture = GroupItem {
            self_ref: "#/furniture".into(),
            children: Some(Vec::new()),
            content_layer: Some("furniture".into()),
            name: Some("_root_".into()),
            label: Some("unspecified".into()),
            ..Default::default()
        };
        Builder {
            doc: DoclingDocument {
                schema_name: Some(SCHEMA_NAME.into()),
                version: Some(SCHEMA_VERSION.into()),
                name: name.into(),
                body: Some(body),
                furniture: Some(furniture),
                groups: Some(Vec::new()),
                texts: Some(Vec::new()),
                tables: Some(Vec::new()),
                pictures: Some(Vec::new()),
                ..Default::default()
            },
            pages: BTreeMap::new(),
        }
    }

    pub fn with_origin(mut self, origin: Origin) -> Self {
        self.doc.origin = Some(origin.into_document_origin());
        self
    }

    pub fn add_page(&mut self, page_no: u32, width: f64, height: f64) {
        self.pages.insert(
            page_no.to_string(),
            PageItem {
                page_no: i64::from(page_no),
                size: Size {
                    width: Some(width),
                    height: Some(height),
                },
                image: None,
            },
        );
    }

    /// Append a child reference to the item named by `parent`.
    fn push_child(&mut self, parent: &str, child: &str) {
        let reference = RefItem {
            ref_: child.to_string(),
        };
        let slot = parent
            .strip_prefix("#/")
            .unwrap_or(parent)
            .split('/')
            .collect::<Vec<_>>();
        match slot.as_slice() {
            ["body"] => {
                if let Some(body) = &mut self.doc.body {
                    body.children.get_or_insert_with(Vec::new).push(reference);
                }
            }
            ["furniture"] => {
                if let Some(furniture) = &mut self.doc.furniture {
                    furniture
                        .children
                        .get_or_insert_with(Vec::new)
                        .push(reference);
                }
            }
            ["texts", n] => {
                if let Some(item) = self
                    .doc
                    .texts
                    .as_mut()
                    .and_then(|items| items.get_mut(n.parse::<usize>().unwrap_or(usize::MAX)))
                {
                    let list = item
                        .as_object_mut()
                        .and_then(|o| o.get_mut("children"))
                        .and_then(|c| c.as_array_mut());
                    match list {
                        Some(list) => list.push(serde_json::to_value(reference).unwrap()),
                        None => {
                            if let Some(object) = item.as_object_mut() {
                                object.insert(
                                    "children".into(),
                                    json!([serde_json::to_value(reference).unwrap()]),
                                );
                            }
                        }
                    }
                }
            }
            ["groups", n] => {
                if let Some(item) = self
                    .doc
                    .groups
                    .as_mut()
                    .and_then(|items| items.get_mut(n.parse::<usize>().unwrap_or(usize::MAX)))
                {
                    if let Some(list) = item
                        .as_object_mut()
                        .and_then(|o| o.get_mut("children"))
                        .and_then(|c| c.as_array_mut())
                    {
                        list.push(serde_json::to_value(reference).unwrap());
                    }
                }
            }
            _ => {}
        }
    }

    /// Add a text item and return its `self_ref`.
    pub fn add_text(&mut self, spec: TextSpec<'_>) -> String {
        let index = self.doc.texts.as_ref().map_or(0, Vec::len);
        let self_ref = format!("#/texts/{index}");
        let item = TextItem {
            self_ref: self_ref.clone(),
            parent: Some(RefItem {
                ref_: spec.parent.to_string(),
            }),
            children: Some(Vec::new()),
            content_layer: Some(spec.layer.into()),
            label: spec.label.to_string(),
            orig: spec.text.clone(),
            text: spec.text,
            prov: Some(spec.prov),
            ..Default::default()
        };
        let mut value = serde_json::to_value(item).unwrap();
        if let Some(level) = spec.level {
            value["level"] = json!(level);
        }
        if let Some(enumerated) = spec.enumerated {
            value["enumerated"] = json!(enumerated);
        }
        if let Some(marker) = spec.marker {
            value["marker"] = json!(marker);
        }
        self.doc.texts.get_or_insert_with(Vec::new).push(value);
        self.push_child(spec.parent, &self_ref);
        self_ref
    }

    /// Add a text item carrying a track source (a timed cue), for the WebVTT
    /// round trip, and return its `self_ref`.
    ///
    /// `settings` is the cue's WebVTT settings list. The DoclingDocument
    /// contract has no field for it, so it is written beside the times on the
    /// first track source (as `settings`); a document without settings is
    /// byte-identical to one built before this parameter existed.
    pub fn add_text_with_source(
        &mut self,
        spec: TextSpec<'_>,
        source: Vec<TrackSource>,
        settings: crate::docling::render::VttCueSettings,
    ) -> String {
        let reference = self.add_text(spec);
        let index = self
            .doc
            .texts
            .as_ref()
            .map_or(0, Vec::len)
            .saturating_sub(1);
        if let Some(item) = self
            .doc
            .texts
            .as_mut()
            .and_then(|items| items.get_mut(index))
        {
            item["source"] = serde_json::to_value(source).unwrap_or(serde_json::Value::Null);
            if !settings.is_empty() {
                if let Some(first) = item
                    .get_mut("source")
                    .and_then(serde_json::Value::as_array_mut)
                    .and_then(|sources| sources.first_mut())
                {
                    first["settings"] =
                        serde_json::to_value(settings).unwrap_or(serde_json::Value::Null);
                }
            }
        }
        reference
    }

    /// Add a group and return its `self_ref`.
    pub fn add_group(&mut self, label: &str, parent: &str, layer: &str) -> String {
        let index = self.doc.groups.as_ref().map_or(0, Vec::len);
        let self_ref = format!("#/groups/{index}");
        let group = GroupItem {
            self_ref: self_ref.clone(),
            parent: Some(RefItem {
                ref_: parent.to_string(),
            }),
            children: Some(Vec::new()),
            content_layer: Some(layer.into()),
            label: Some(label.into()),
            name: Some("group".into()),
            ..Default::default()
        };
        self.doc
            .groups
            .get_or_insert_with(Vec::new)
            .push(serde_json::to_value(group).unwrap());
        self.push_child(parent, &self_ref);
        self_ref
    }

    /// Add a table item and return its `self_ref`.
    pub fn add_table(
        &mut self,
        data: TableData,
        parent: &str,
        layer: &str,
        prov: Vec<ProvenanceItem>,
    ) -> String {
        let index = self.doc.tables.as_ref().map_or(0, Vec::len);
        let self_ref = format!("#/tables/{index}");
        let item = TableItem {
            self_ref: self_ref.clone(),
            parent: Some(RefItem {
                ref_: parent.to_string(),
            }),
            children: Some(Vec::new()),
            content_layer: Some(layer.into()),
            label: Some("table".into()),
            data,
            prov: Some(prov),
            ..Default::default()
        };
        self.doc.tables.get_or_insert_with(Vec::new).push(item);
        self.push_child(parent, &self_ref);
        self_ref
    }

    /// Add a picture item and return its `self_ref`.
    pub fn add_picture(&mut self, parent: &str, layer: &str, prov: Vec<ProvenanceItem>) -> String {
        let index = self.doc.pictures.as_ref().map_or(0, Vec::len);
        let self_ref = format!("#/pictures/{index}");
        let item = PictureItem {
            self_ref: self_ref.clone(),
            parent: Some(RefItem {
                ref_: parent.to_string(),
            }),
            children: Some(Vec::new()),
            content_layer: Some(layer.into()),
            label: Some("picture".into()),
            prov: Some(prov),
            ..Default::default()
        };
        self.doc.pictures.get_or_insert_with(Vec::new).push(item);
        self.push_child(parent, &self_ref);
        self_ref
    }

    pub fn finish(mut self) -> DoclingDocument {
        self.doc.pages = if self.pages.is_empty() {
            None
        } else {
            Some(self.pages)
        };
        self.doc
    }
}

// ── Markdown source ─────────────────────────────────────────────────────────

fn inline_text(inlines: &[crate::markdown::Inline]) -> String {
    use crate::markdown::Inline;
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(t) | Inline::Code(t) => out.push_str(t),
            Inline::Emphasis(v) | Inline::Strong(v) => out.push_str(&inline_text(v)),
            Inline::Link { text, .. } => out.push_str(&inline_text(text)),
            Inline::Image { alt, .. } => out.push_str(alt),
        }
    }
    out
}

fn markdown_table(
    alignments: &[crate::markdown::Align],
    header: &[Vec<crate::markdown::Inline>],
    rows: &[Vec<Vec<crate::markdown::Inline>>],
) -> TableData {
    let width = header
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    let mut cells: Vec<serde_json::Value> = Vec::new();
    let mut push = |row: usize, col: usize, text: String, header: bool| {
        let cell = TableCell {
            start_row_offset_idx: row as i64,
            end_row_offset_idx: row as i64 + 1,
            start_col_offset_idx: col as i64,
            end_col_offset_idx: col as i64 + 1,
            text,
            column_header: Some(header),
            row_header: Some(false),
            ..Default::default()
        };
        cells.push(serde_json::to_value(cell).unwrap());
    };
    for (col, cell) in header.iter().enumerate() {
        push(0, col, inline_text(cell), true);
    }
    for (r, row) in rows.iter().enumerate() {
        for (col, cell) in row.iter().enumerate() {
            push(r + 1, col, inline_text(cell), false);
        }
    }
    let _ = alignments;
    TableData {
        num_rows: Some((rows.len() + 1) as i64),
        num_cols: Some(width as i64),
        table_cells: Some(cells),
        ..Default::default()
    }
}

impl Builder {
    fn add_markdown_nodes(
        &mut self,
        doc: &crate::markdown::MarkdownDocument,
        nodes: &[usize],
        parent: &str,
    ) {
        use crate::markdown::NodeKind;
        for &index in nodes {
            let node = &doc.nodes[index];
            match &node.kind {
                NodeKind::Heading { level, inline } => {
                    self.add_text(
                        TextSpec::new("section_header", inline_text(inline), parent)
                            .level(u32::from(*level)),
                    );
                }
                NodeKind::Paragraph { inline } => {
                    self.add_text(TextSpec::new("text", inline_text(inline), parent));
                }
                NodeKind::CodeBlock { lang, code } => {
                    let r = self.add_text(TextSpec::new("code", code.clone(), parent));
                    if let Some(lang) = lang {
                        if let Some(item) = self
                            .doc
                            .texts
                            .as_mut()
                            .and_then(|t| t.last_mut())
                            .and_then(|v| v.as_object_mut())
                        {
                            item.insert("code_language".into(), json!(lang));
                        }
                    }
                    let _ = r;
                }
                NodeKind::BlockQuote => {
                    self.add_markdown_nodes(doc, &node.children, parent);
                }
                NodeKind::List { ordered, start, .. } => {
                    let label = if *ordered { "ordered_list" } else { "list" };
                    let group = self.add_group(label, parent, "body");
                    let mut number = *start;
                    for &item_index in &node.children {
                        let item = &doc.nodes[item_index];
                        let first_text = item
                            .children
                            .iter()
                            .find_map(|&c| match &doc.nodes[c].kind {
                                NodeKind::Paragraph { inline } => Some(inline_text(inline)),
                                NodeKind::Heading { inline, .. } => Some(inline_text(inline)),
                                _ => None,
                            })
                            .unwrap_or_default();
                        let spec = if *ordered {
                            let spec = TextSpec::new("list_item", first_text, &group)
                                .enumerated(true, format!("{number}."));
                            number += 1;
                            spec
                        } else {
                            TextSpec::new("list_item", first_text, &group)
                        };
                        let item_ref = self.add_text(spec);
                        // Everything else in the item (nested lists, tables, ...) becomes
                        // a child of the list item.
                        let mut consumed_first = false;
                        for &child_index in &item.children {
                            let is_first_text = !consumed_first
                                && matches!(
                                    doc.nodes[child_index].kind,
                                    NodeKind::Paragraph { .. } | NodeKind::Heading { .. }
                                );
                            if is_first_text {
                                consumed_first = true;
                                continue;
                            }
                            self.add_markdown_nodes(doc, &[child_index], &item_ref);
                        }
                    }
                    let _ = group;
                }
                NodeKind::ListItem => {
                    self.add_markdown_nodes(doc, &node.children, parent);
                }
                NodeKind::Table {
                    alignments,
                    header,
                    rows,
                } => {
                    let data = markdown_table(alignments, header, rows);
                    self.add_table(data, parent, "body", Vec::new());
                }
            }
        }
    }
}

/// Export a parsed Markdown document.
pub fn from_markdown_document(doc: &crate::markdown::MarkdownDocument) -> DoclingDocument {
    let mut builder = Builder::new("document");
    builder.add_markdown_nodes(doc, &doc.roots, "#/body");
    builder.finish()
}

/// Export Markdown text.
pub fn from_markdown(markdown: &str) -> DoclingDocument {
    from_markdown_document(&crate::markdown::parse(markdown))
}

/// Export a WebVTT transcript: one text item per cue, carrying the cue's
/// identifier, times and settings as its `source`, so the document keeps the
/// time structure and the WebVTT render can write the cues back.
pub fn from_vtt(transcript: &crate::webvtt::Transcript) -> DoclingDocument {
    let mut builder = Builder::new("document");
    for cue in &transcript.cues {
        let source = TrackSource {
            identifier: cue.id.clone(),
            start_time: crate::docling::render::parse_vtt_timestamp(&cue.start),
            end_time: crate::docling::render::parse_vtt_timestamp(&cue.end),
            kind: Some("captions".into()),
            voice: None,
        };
        builder.add_text_with_source(
            TextSpec::new("text", cue.text.clone(), "#/body"),
            vec![source],
            crate::docling::render::VttCueSettings::parse(&cue.settings),
        );
    }
    builder.finish()
}

// ── ast::Doc source ────────────────────────────────────────────────────────

fn ast_inlines(inlines: &[crate::ast::Inline]) -> String {
    crate::ast::inlines_text(inlines)
}

fn ast_table(table: &crate::ast::Table) -> TableData {
    let head_rows = table.head.len();
    let all_rows: Vec<&[crate::ast::Cell]> = table
        .head
        .iter()
        .chain(table.rows.iter())
        .map(Vec::as_slice)
        .collect();
    // Active non-overlapping intervals are the already occupied columns of
    // preceding rowspans. Keep a sparse set, not a dense rows×columns grid;
    // consume each interval at most once while placing a row's ordered cells.
    let mut num_rows = all_rows.len();
    let mut num_cols = 0;
    let mut active: Vec<(usize, usize, usize)> = Vec::new();
    let mut cells = Vec::new();
    for (r, row) in all_rows.iter().enumerate() {
        active.retain(|&(_, _, until)| until > r);
        active.sort_unstable_by_key(|&(start, _, _)| start);
        let mut col = 0usize;
        let mut cursor = 0;
        let mut future = Vec::new();
        for cell in *row {
            let colspan = cell.colspan.max(1);
            let rowspan = cell.rowspan.max(1);
            // Find the first contiguous gap wide enough for this cell.
            while cursor < active.len() {
                let (start, end, _) = active[cursor];
                if end <= col {
                    cursor += 1;
                    continue;
                }
                if start >= col.saturating_add(colspan) {
                    break;
                }
                col = end;
                cursor += 1;
            }
            let end_col = col.saturating_add(colspan);
            let end_row = r.saturating_add(rowspan);
            num_cols = num_cols.max(end_col);
            num_rows = num_rows.max(end_row);
            if rowspan > 1 {
                future.push((col, end_col, end_row));
            }
            let text = cell
                .blocks
                .iter()
                .map(|b| match b {
                    crate::ast::Block::Para(v) | crate::ast::Block::Plain(v) => ast_inlines(v),
                    crate::ast::Block::Heading { inlines, .. } => ast_inlines(inlines),
                    _ => String::new(),
                })
                .collect::<Vec<_>>()
                .join("\n");
            let tc = TableCell {
                start_row_offset_idx: r as i64,
                end_row_offset_idx: end_row as i64,
                start_col_offset_idx: col as i64,
                end_col_offset_idx: end_col as i64,
                text,
                col_span: Some(colspan as i64),
                row_span: Some(rowspan as i64),
                column_header: Some(r < head_rows),
                row_header: Some(false),
                ..Default::default()
            };
            cells.push(serde_json::to_value(tc).unwrap());
            col = end_col;
        }
        active.extend(future);
    }
    TableData {
        num_rows: Some(num_rows as i64),
        num_cols: Some(num_cols as i64),
        table_cells: Some(cells),
        ..Default::default()
    }
}

impl Builder {
    fn add_ast_blocks(&mut self, blocks: &[crate::ast::Block], parent: &str) {
        use crate::ast::Block;
        for block in blocks {
            match block {
                Block::Para(inlines) | Block::Plain(inlines) => {
                    self.add_text(TextSpec::new("text", ast_inlines(inlines), parent));
                }
                Block::Heading { level, inlines, .. } => {
                    self.add_text(
                        TextSpec::new("section_header", ast_inlines(inlines), parent)
                            .level(u32::from(*level)),
                    );
                }
                Block::Code { lang, text } => {
                    let _ = lang;
                    self.add_text(TextSpec::new("code", text.clone(), parent));
                }
                Block::Quote(children) => self.add_ast_blocks(children, parent),
                Block::BulletList(items) => {
                    let group = self.add_group("list", parent, "body");
                    for item in items {
                        self.add_ast_list_item(item, &group, false, None);
                    }
                }
                Block::OrderedList { start, items, .. } => {
                    let group = self.add_group("ordered_list", parent, "body");
                    for (i, item) in items.iter().enumerate() {
                        self.add_ast_list_item(
                            item,
                            &group,
                            true,
                            Some(format!("{}.", *start as usize + i)),
                        );
                    }
                }
                Block::DefList(items) => {
                    for (term, defs) in items {
                        self.add_text(TextSpec::new("text", ast_inlines(term), parent));
                        for d in defs {
                            self.add_ast_blocks(d, parent);
                        }
                    }
                }
                Block::Table(table) => {
                    self.add_table(ast_table(table), parent, "body", Vec::new());
                }
                Block::Figure { url, caption } => {
                    let picture = self.add_picture(parent, "body", Vec::new());
                    if !caption.is_empty() {
                        self.add_text(TextSpec::new("caption", ast_inlines(caption), &picture));
                    }
                    let _ = url;
                }
                Block::Rule => {
                    self.add_text(TextSpec::new("text", "---", parent));
                }
                Block::Raw { text, .. } => {
                    self.add_text(TextSpec::new("text", text.clone(), parent));
                }
                Block::Div { blocks, .. } => {
                    let group = self.add_group("section", parent, "body");
                    self.add_ast_blocks(blocks, &group);
                }
            }
        }
    }

    fn add_ast_list_item(
        &mut self,
        blocks: &[crate::ast::Block],
        group: &str,
        ordered: bool,
        marker: Option<String>,
    ) {
        let first = blocks.iter().find_map(|b| match b {
            crate::ast::Block::Para(v) | crate::ast::Block::Plain(v) => Some(ast_inlines(v)),
            _ => None,
        });
        let mut spec = TextSpec::new("list_item", first.clone().unwrap_or_default(), group);
        if ordered {
            spec = spec.enumerated(true, marker.unwrap_or_else(|| "1.".into()));
        }
        let item = self.add_text(spec);
        let mut skipped = false;
        for block in blocks {
            if !skipped
                && first.is_some()
                && matches!(
                    block,
                    crate::ast::Block::Para(_) | crate::ast::Block::Plain(_)
                )
            {
                skipped = true;
                continue;
            }
            self.add_ast_blocks(std::slice::from_ref(block), &item);
        }
    }
}

/// Export a shared AST document. Its blocks have no page geometry, so `prov`
/// is empty and `pages` is absent.
pub fn from_ast(doc: &crate::ast::Doc) -> DoclingDocument {
    let mut builder = Builder::new("document");
    if !doc.meta.title.is_empty() {
        builder.add_text(
            TextSpec::new("section_header", ast_inlines(&doc.meta.title), "#/body").level(1),
        );
    }
    builder.add_ast_blocks(&doc.blocks, "#/body");
    builder.finish()
}

// ── DocumentGraph source (PDF, with geometry) ─────────────────────────────

fn graph_bbox(bbox: crate::graph::BBox, page_height: f64) -> BoundingBox {
    if page_height > 0.0 {
        // The graph's boxes are PDF user space (origin lower-left); docling's
        // default is TOPLEFT, so flip y.
        BoundingBox {
            l: bbox.x,
            r: bbox.x + bbox.width,
            t: page_height - (bbox.y + bbox.height),
            b: page_height - bbox.y,
            coord_origin: Some("TOPLEFT".into()),
        }
    } else {
        BoundingBox {
            l: bbox.x,
            r: bbox.x + bbox.width,
            t: bbox.y + bbox.height,
            b: bbox.y,
            coord_origin: Some("BOTTOMLEFT".into()),
        }
    }
}

fn graph_prov(
    page_no: u32,
    bbox: Option<crate::graph::BBox>,
    page_height: f64,
    text_len: usize,
) -> Vec<ProvenanceItem> {
    match bbox {
        Some(bbox) => vec![ProvenanceItem {
            page_no: i64::from(page_no),
            bbox: graph_bbox(bbox, page_height),
            charspan: vec![0, text_len as i64],
        }],
        None => Vec::new(),
    }
}

/// Export a PDF `DocumentGraph`: one `pages` entry per page (with its size),
/// and `prov` (page + bbox) on every region that carries a box.
pub fn from_graph(graph: &crate::graph::DocumentGraph) -> DoclingDocument {
    use crate::graph::RegionKind;
    let mut builder = Builder::new("document");
    for page in &graph.pages {
        builder.add_page(page.number, page.width_pts, page.height_pts);
    }
    for page in &graph.pages {
        let page_no = page.number;
        let page_height = page.height_pts;
        let mut regions: Vec<&crate::graph::Region> = page.regions.iter().collect();
        regions.sort_by_key(|r| r.reading_order);
        for region in regions {
            let text = region.text();
            let prov = graph_prov(page_no, region.bbox, page_height, text.len());
            let (label, layer, level): (&str, &str, Option<u32>) = match region.kind {
                RegionKind::Title => ("section_header", "body", Some(1)),
                RegionKind::Paragraph => ("text", "body", None),
                RegionKind::List => ("list_item", "body", None),
                RegionKind::Caption => ("caption", "body", None),
                RegionKind::Figure => ("picture", "body", None),
                RegionKind::HeaderFooter => {
                    let lowered = text.to_lowercase();
                    if lowered.contains("page") || lowered.contains("footer") {
                        ("page_footer", "furniture", None)
                    } else {
                        ("page_header", "furniture", None)
                    }
                }
                RegionKind::Formula => ("formula", "body", None),
                RegionKind::Form => ("form", "body", None),
                RegionKind::Table => {
                    let cells: Vec<(usize, usize, String, Option<crate::graph::BBox>)> = region
                        .spans
                        .iter()
                        .filter_map(|s| s.cell.map(|(r, c)| (r, c, s.text.clone(), s.bbox)))
                        .collect();
                    if cells.is_empty() {
                        ("text", "body", None)
                    } else {
                        let rows = cells.iter().map(|c| c.0 + 1).max().unwrap_or(0);
                        let cols = cells.iter().map(|c| c.1 + 1).max().unwrap_or(0);
                        let table_cells: Vec<serde_json::Value> = cells
                            .iter()
                            .map(|(r, c, t, bbox)| {
                                let cell = TableCell {
                                    start_row_offset_idx: *r as i64,
                                    end_row_offset_idx: *r as i64 + 1,
                                    start_col_offset_idx: *c as i64,
                                    end_col_offset_idx: *c as i64 + 1,
                                    text: t.clone(),
                                    column_header: Some(*r == 0),
                                    row_header: Some(false),
                                    bbox: bbox.map(|b| graph_bbox(b, page_height)),
                                    ..Default::default()
                                };
                                serde_json::to_value(cell).unwrap()
                            })
                            .collect();
                        let data = TableData {
                            num_rows: Some(rows as i64),
                            num_cols: Some(cols as i64),
                            table_cells: Some(table_cells),
                            ..Default::default()
                        };
                        builder.add_table(data, "#/body", "body", prov);
                        continue;
                    }
                }
                RegionKind::Unknown => ("text", "body", None),
            };
            if label == "picture" {
                builder.add_picture("#/body", layer, prov);
            } else {
                let mut spec = TextSpec::new(label, text, "#/body").layer(layer).prov(prov);
                if let Some(level) = level {
                    spec = spec.level(level);
                }
                builder.add_text(spec);
            }
        }
    }
    builder.finish()
}

// ── Entry points ───────────────────────────────────────────────────────────

/// Export in-memory bytes by extension. PDF goes through its Markdown
/// projection (no page geometry without a path); every other format goes
/// through its Markdown output.
pub fn convert_bytes(
    extension: &str,
    data: &[u8],
    filename: &str,
) -> Result<DoclingDocument, String> {
    let origin = Origin::from_bytes(filename, mimetype_for_extension(extension), data);
    let ext = extension.to_ascii_lowercase();
    if ext == "pdf" {
        let markdown = crate::pdf::extract_markdown(data).map_err(|e| e.to_string())?;
        let graph = crate::graph::from_native_markdown(&markdown, "superdocuments-native");
        let mut doc = from_graph(&graph);
        doc.origin = Some(origin.into_document_origin());
        return Ok(doc);
    }
    if ext == "vtt" || ext == "webvtt" {
        let mut doc = from_vtt(&crate::webvtt::parse(data)?);
        doc.origin = Some(origin.into_document_origin());
        return Ok(doc);
    }
    let markdown = crate::document::convert_bytes(extension, data)?;
    let mut doc = from_markdown(&markdown);
    doc.origin = Some(origin.into_document_origin());
    Ok(doc)
}

/// Export a file by extension. A PDF path keeps its page geometry and
/// provenance; every other format goes through its Markdown output.
pub fn convert_path(path: &Path) -> Result<DoclingDocument, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("document");
    let origin = Origin::from_bytes(filename, mimetype_for_extension(&extension), &data);
    if extension == "pdf" {
        let graph = crate::graph::from_pdf_path(path).map_err(|e| e.to_string())?;
        let mut doc = from_graph(&graph);
        doc.origin = Some(origin.into_document_origin());
        return Ok(doc);
    }
    if extension == "vtt" || extension == "webvtt" {
        let mut doc = from_vtt(&crate::webvtt::parse(&data)?);
        doc.origin = Some(origin.into_document_origin());
        return Ok(doc);
    }
    let markdown = crate::document::convert_path(path)?;
    let mut doc = from_markdown(&markdown);
    doc.origin = Some(origin.into_document_origin());
    Ok(doc)
}

impl DoclingDocument {
    /// Serialise to a JSON value (the same shape docling-core reads with
    /// `DoclingDocument.model_validate_json`).
    pub fn export_to_dict(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }

    /// Serialise to compact JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Serialise to pretty JSON.
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The Doctags linear form: the body's items in reading order.
    pub fn export_to_doctags(&self) -> String {
        let mut out = String::from("<doctag>");
        let renderer = Doctags::new(self);
        for child in renderer.children_of("#/body") {
            renderer.render(&child, &mut out);
        }
        out.push_str("</doctag>\n");
        out
    }
}

// ── Doctags ────────────────────────────────────────────────────────────────

struct Doctags<'a> {
    doc: &'a DoclingDocument,
}

impl<'a> Doctags<'a> {
    fn new(doc: &'a DoclingDocument) -> Self {
        Doctags { doc }
    }

    fn item(&self, reference: &str) -> Option<&'a serde_json::Value> {
        let rest = reference.strip_prefix("#/")?;
        let mut parts = rest.split('/');
        let kind = parts.next()?;
        let index = parts.next()?.parse::<usize>().ok()?;
        match kind {
            "texts" => self.doc.texts.as_ref()?.get(index),
            "groups" => self.doc.groups.as_ref()?.get(index),
            _ => None,
        }
    }

    fn children_of(&self, reference: &str) -> Vec<String> {
        let value = match reference {
            "#/body" => self
                .doc
                .body
                .as_ref()
                .map(|b| serde_json::to_value(b).unwrap()),
            "#/furniture" => self
                .doc
                .furniture
                .as_ref()
                .map(|b| serde_json::to_value(b).unwrap()),
            _ => self.item(reference).cloned(),
        };
        value
            .as_ref()
            .and_then(|v| v.get("children"))
            .and_then(|c| c.as_array())
            .map(|children| {
                children
                    .iter()
                    .filter_map(|c| c.get("$ref").and_then(|r| r.as_str()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn text_item(&self, reference: &str) -> Option<&'a serde_json::Value> {
        let rest = reference.strip_prefix("#/texts/")?;
        let index = rest.parse::<usize>().ok()?;
        self.doc.texts.as_ref()?.get(index)
    }

    fn group_item(&self, reference: &str) -> Option<&'a serde_json::Value> {
        let rest = reference.strip_prefix("#/groups/")?;
        let index = rest.parse::<usize>().ok()?;
        self.doc.groups.as_ref()?.get(index)
    }

    fn table_item(&self, reference: &str) -> Option<&'a TableItem> {
        let rest = reference.strip_prefix("#/tables/")?;
        let index = rest.parse::<usize>().ok()?;
        self.doc.tables.as_ref()?.get(index)
    }

    fn picture_item(&self, reference: &str) -> Option<&'a PictureItem> {
        let rest = reference.strip_prefix("#/pictures/")?;
        let index = rest.parse::<usize>().ok()?;
        self.doc.pictures.as_ref()?.get(index)
    }

    fn tag(label: &str, level: Option<u64>) -> String {
        match label {
            "section_header" => format!("section_header_level_{}", level.unwrap_or(1)),
            "list_item" => "list_item".to_string(),
            "text" => "text".to_string(),
            "title" => "title".to_string(),
            "caption" => "caption".to_string(),
            "footnote" => "footnote".to_string(),
            "formula" => "formula".to_string(),
            "code" => "code".to_string(),
            "reference" => "reference".to_string(),
            "page_header" => "page_header".to_string(),
            "page_footer" => "page_footer".to_string(),
            "document_index" => "document_index".to_string(),
            "picture" => "picture".to_string(),
            "table" => "table".to_string(),
            other => other.to_string(),
        }
    }

    fn render(&self, reference: &str, out: &mut String) {
        if let Some(item) = self.text_item(reference) {
            let label = item.get("label").and_then(|l| l.as_str()).unwrap_or("text");
            let level = item.get("level").and_then(|l| l.as_u64());
            let tag = Self::tag(label, level);
            let text = item.get("text").and_then(|t| t.as_str()).unwrap_or("");
            out.push_str(&format!("<{tag}>{}</{tag}>\n", escape_doctag(text)));
            for child in self.children_of(reference) {
                self.render(&child, out);
            }
            return;
        }
        if let Some(group) = self.group_item(reference) {
            let label = group
                .get("label")
                .and_then(|l| l.as_str())
                .unwrap_or("unspecified");
            let (open, close) = match label {
                "list" => ("<unordered_list>", "</unordered_list>"),
                "ordered_list" => ("<ordered_list>", "</ordered_list>"),
                _ => ("", ""),
            };
            if !open.is_empty() {
                out.push_str(open);
                out.push('\n');
            }
            for child in self.children_of(reference) {
                self.render(&child, out);
            }
            if !close.is_empty() {
                out.push_str(close);
                out.push('\n');
            }
            return;
        }
        if let Some(table) = self.table_item(reference) {
            out.push_str("<table>\n");
            let mut rows: BTreeMap<i64, Vec<(i64, String)>> = BTreeMap::new();
            for cell in table.data.table_cells.iter().flatten() {
                let row = cell
                    .get("start_row_offset_idx")
                    .and_then(|r| r.as_i64())
                    .unwrap_or(0);
                let col = cell
                    .get("start_col_offset_idx")
                    .and_then(|c| c.as_i64())
                    .unwrap_or(0);
                let text = cell
                    .get("text")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .to_string();
                rows.entry(row).or_default().push((col, text));
            }
            for (_, mut cells) in rows {
                cells.sort_by_key(|c| c.0);
                out.push_str("<row>");
                for (_, text) in cells {
                    out.push_str(&format!("<cell>{}</cell>", escape_doctag(&text)));
                }
                out.push_str("</row>\n");
            }
            out.push_str("</table>\n");
            return;
        }
        if self.picture_item(reference).is_some() {
            out.push_str("<picture>\n");
            for child in self.children_of(reference) {
                self.render(&child, out);
            }
            out.push_str("</picture>\n");
        }
    }
}

fn escape_doctag(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod ast_table_occupancy_tests {
    use super::*;
    fn cell(text: &str, colspan: usize, rowspan: usize) -> crate::ast::Cell {
        crate::ast::Cell {
            blocks: vec![crate::ast::Block::Plain(vec![crate::ast::Inline::Text(
                text.to_owned(),
            )])],
            colspan,
            rowspan,
        }
    }
    fn assert_geometry(data: &TableData, expected: &[(&str, i64, i64, i64, i64)]) {
        let cells: Vec<TableCell> = data
            .table_cells
            .as_ref()
            .unwrap()
            .iter()
            .cloned()
            .map(|v| serde_json::from_value(v).unwrap())
            .collect();
        let actual: Vec<_> = cells
            .iter()
            .map(|c| {
                (
                    c.text.as_str(),
                    c.start_row_offset_idx,
                    c.end_row_offset_idx,
                    c.start_col_offset_idx,
                    c.end_col_offset_idx,
                )
            })
            .collect();
        assert_eq!(actual, expected);
        let mut occupied = std::collections::BTreeSet::new();
        for c in &cells {
            for r in c.start_row_offset_idx..c.end_row_offset_idx {
                for col in c.start_col_offset_idx..c.end_col_offset_idx {
                    assert!(occupied.insert((r, col)));
                }
            }
        }
    }
    #[test]
    fn rowspan_reserves_columns_in_short_following_rows() {
        let t = crate::ast::Table {
            head: vec![vec![cell("Merged header", 2, 2), cell("C", 1, 1)]],
            rows: vec![
                vec![cell("D", 1, 1)],
                vec![cell("E", 1, 1), cell("F", 2, 1)],
            ],
            ..Default::default()
        };
        let d = ast_table(&t);
        assert_eq!((d.num_rows, d.num_cols), (Some(3), Some(3)));
        assert_geometry(
            &d,
            &[
                ("Merged header", 0, 2, 0, 2),
                ("C", 0, 1, 2, 3),
                ("D", 1, 2, 2, 3),
                ("E", 2, 3, 0, 1),
                ("F", 2, 3, 1, 3),
            ],
        );
    }
    #[test]
    fn staggered_active_intervals_and_colspan_find_contiguous_slots() {
        let mut multiline = cell("first", 2, 1);
        multiline
            .blocks
            .push(crate::ast::Block::Plain(vec![crate::ast::Inline::Text(
                "second".into(),
            )]));
        let t = crate::ast::Table {
            rows: vec![
                vec![
                    cell("A", 1, 1),
                    cell("B", 1, 2),
                    cell("C", 1, 1),
                    cell("D", 1, 3),
                ],
                vec![multiline],
                vec![cell("E", 3, 1), cell("F", 1, 1)],
            ],
            ..Default::default()
        };
        let d = ast_table(&t);
        assert_eq!((d.num_rows, d.num_cols), (Some(3), Some(6)));
        assert_geometry(
            &d,
            &[
                ("A", 0, 1, 0, 1),
                ("B", 0, 2, 1, 2),
                ("C", 0, 1, 2, 3),
                ("D", 0, 3, 3, 4),
                ("first\nsecond", 1, 2, 4, 6),
                ("E", 2, 3, 0, 3),
                ("F", 2, 3, 4, 5),
            ],
        );
    }
}
