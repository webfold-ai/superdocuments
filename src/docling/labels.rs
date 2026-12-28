//! The closed label vocabularies of the DoclingDocument contract, and a
//! structural validator for an exported document.
//!
//! The two label lists are compiled in from the files committed beside the
//! schema (`benches/docling-contract/labels.txt` and `group-labels.txt`), which
//! were read from `docling_core.types.doc.labels.DocItemLabel` and `GroupLabel`
//! in docling-core 2.110.0. Nothing here is transcribed from memory: the
//! exporter writes only strings that appear in these lists, and [`validate`]
//! rejects a document that carries anything else.

use crate::docling::types::{DoclingDocument, SCHEMA_NAME, SCHEMA_VERSION};

/// `DocItemLabel` values, one per line, from docling-core 2.110.0.
pub const DOC_ITEM_LABELS_TXT: &str = include_str!("../../benches/docling-contract/labels.txt");
/// `GroupLabel` values, one per line, from docling-core 2.110.0.
pub const GROUP_LABELS_TXT: &str = include_str!("../../benches/docling-contract/group-labels.txt");

/// `ContentLayer` values from the committed schema.
pub const CONTENT_LAYERS: &[&str] = &["body", "furniture", "background", "invisible", "notes"];

fn lines(txt: &'static str) -> impl Iterator<Item = &'static str> {
    txt.lines().map(str::trim).filter(|l| !l.is_empty())
}

/// Iterate the closed `DocItemLabel` set.
pub fn doc_item_labels() -> impl Iterator<Item = &'static str> {
    lines(DOC_ITEM_LABELS_TXT)
}

/// Iterate the closed `GroupLabel` set.
pub fn group_labels() -> impl Iterator<Item = &'static str> {
    lines(GROUP_LABELS_TXT)
}

/// Whether `label` is a `DocItemLabel`.
pub fn is_doc_item_label(label: &str) -> bool {
    doc_item_labels().any(|l| l == label)
}

/// Whether `label` is a `GroupLabel`.
pub fn is_group_label(label: &str) -> bool {
    group_labels().any(|l| l == label)
}

/// Whether `layer` is a `ContentLayer`.
pub fn is_content_layer(layer: &str) -> bool {
    CONTENT_LAYERS.contains(&layer)
}

fn collect_self_refs(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::String(s)) = map.get("self_ref") {
                out.push(s.clone());
            }
            for v in map.values() {
                collect_self_refs(v, out);
            }
        }
        serde_json::Value::Array(items) => {
            for v in items {
                collect_self_refs(v, out);
            }
        }
        _ => {}
    }
}

fn check_refs(
    value: &serde_json::Value,
    known: &std::collections::BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::String(r)) = map.get("$ref") {
                if !known.contains(r) {
                    errors.push(format!("dangling reference {r}"));
                }
            }
            for v in map.values() {
                check_refs(v, known, errors);
            }
        }
        serde_json::Value::Array(items) => {
            for v in items {
                check_refs(v, known, errors);
            }
        }
        _ => {}
    }
}

fn check_label(value: &serde_json::Value, group: bool, where_: &str, errors: &mut Vec<String>) {
    let Some(label) = value.get("label").and_then(|l| l.as_str()) else {
        return;
    };
    let ok = if group {
        is_group_label(label)
    } else {
        is_doc_item_label(label)
    };
    if !ok {
        errors.push(format!(
            "{where_}: label {label:?} is not a {}",
            if group { "GroupLabel" } else { "DocItemLabel" }
        ));
    }
}

/// Check an exported document against the contract's closed sets and its own
/// reference graph: schema name and version, every item label, every
/// `parent`/`children`/`$ref` target, duplicate `self_ref`s, and page keys.
///
/// An empty vector means the document is structurally valid. It does not
/// replace docling-core's own validation in the conformance receipt.
pub fn validate(doc: &DoclingDocument) -> Vec<String> {
    let mut errors = Vec::new();
    match doc.schema_name.as_deref() {
        Some(s) if s == SCHEMA_NAME => {}
        other => errors.push(format!(
            "schema_name is {other:?}, expected {SCHEMA_NAME:?}"
        )),
    }
    match doc.version.as_deref() {
        Some(v) if v == SCHEMA_VERSION => {}
        other => errors.push(format!("version is {other:?}, expected {SCHEMA_VERSION:?}")),
    }

    let value = serde_json::to_value(doc).unwrap_or(serde_json::Value::Null);
    let mut refs = Vec::new();
    collect_self_refs(&value, &mut refs);
    let mut seen = std::collections::BTreeSet::new();
    for r in &refs {
        if !seen.insert(r.clone()) {
            errors.push(format!("duplicate self_ref {r}"));
        }
    }

    if let Some(body) = &doc.body {
        let v = serde_json::to_value(body).unwrap_or_default();
        check_label(&v, true, "body", &mut errors);
    }
    if let Some(furniture) = &doc.furniture {
        let v = serde_json::to_value(furniture).unwrap_or_default();
        check_label(&v, true, "furniture", &mut errors);
    }
    if let Some(texts) = &doc.texts {
        for (i, t) in texts.iter().enumerate() {
            check_label(t, false, &format!("texts[{i}]"), &mut errors);
        }
    }
    if let Some(groups) = &doc.groups {
        for (i, g) in groups.iter().enumerate() {
            check_label(g, true, &format!("groups[{i}]"), &mut errors);
        }
    }
    for (i, t) in doc.tables.iter().flatten().enumerate() {
        let v = serde_json::to_value(t).unwrap_or_default();
        check_label(&v, false, &format!("tables[{i}]"), &mut errors);
        if let Err(error) = super::table_index::TableIndex::new(&t.data) {
            errors.push(format!("tables[{i}]: {error}"));
        }
    }
    for (i, p) in doc.pictures.iter().flatten().enumerate() {
        let v = serde_json::to_value(p).unwrap_or_default();
        check_label(&v, false, &format!("pictures[{i}]"), &mut errors);
    }

    check_refs(&value, &seen, &mut errors);

    if let Some(pages) = &doc.pages {
        for (key, page) in pages {
            if key != &page.page_no.to_string() {
                errors.push(format!(
                    "pages key {key:?} does not match page_no {}",
                    page.page_no
                ));
            }
        }
    }
    errors
}
