//! The DoclingDocument contract's own tests: the committed docling fixture
//! round-trips through the generated types, and each exporter produces a
//! structurally valid document with only closed-set labels.

#![cfg(feature = "docling")]

use std::path::Path;

use superdocuments::docling::{
    from_ast, from_graph, from_markdown, validate, DoclingDocument, SCHEMA_NAME, SCHEMA_VERSION,
};

fn fixtures() -> Vec<std::path::PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("benches/docling-contract/fixtures");
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .expect("fixtures directory")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    paths
}

#[test]
fn real_docling_fixtures_round_trip_through_the_generated_types() {
    let paths = fixtures();
    assert!(!paths.is_empty(), "no fixtures committed");
    for path in paths {
        let original: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let document: DoclingDocument = serde_json::from_value(original.clone())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let again = serde_json::to_value(&document).unwrap();
        assert_eq!(original, again, "{} did not round-trip", path.display());
        assert_eq!(
            validate(&document),
            Vec::<String>::new(),
            "{} is not structurally valid",
            path.display()
        );
    }
}

#[test]
fn markdown_export_is_valid_and_uses_closed_labels() {
    let markdown = "\
# A title

A paragraph with **bold** and `code`.

## A section

- one
- two
  - nested

1. first
2. second

| a | b |
| --- | --- |
| 1 | 2 |

```rust
fn main() {}
```
";
    let document = from_markdown(markdown);
    assert_eq!(validate(&document), Vec::<String>::new());
    assert_eq!(document.schema_name.as_deref(), Some(SCHEMA_NAME));
    assert_eq!(document.version.as_deref(), Some(SCHEMA_VERSION));
    let doctags = document.export_to_doctags();
    assert!(doctags.starts_with("<doctag>"));
    assert!(doctags.contains("<section_header_level_1>A title</section_header_level_1>"));
    assert!(doctags.contains("<unordered_list>"));
    assert!(doctags.contains("<ordered_list>"));
    assert!(doctags.trim_end().ends_with("</doctag>"));
}

#[test]
fn ast_export_is_valid() {
    let doc = superdocuments::ast::Doc {
        meta: superdocuments::ast::Meta {
            title: vec![superdocuments::ast::Inline::Text("Title".into())],
            ..Default::default()
        },
        blocks: vec![
            superdocuments::ast::Block::Heading {
                level: 2,
                inlines: vec![superdocuments::ast::Inline::Text("Section".into())],
                id: None,
            },
            superdocuments::ast::Block::Para(vec![superdocuments::ast::Inline::Text(
                "Body.".into(),
            )]),
            superdocuments::ast::Block::BulletList(vec![vec![superdocuments::ast::Block::Plain(
                vec![superdocuments::ast::Inline::Text("item".into())],
            )]]),
            superdocuments::ast::Block::Table(superdocuments::ast::Table {
                head: vec![vec![superdocuments::ast::Cell::text(vec![
                    superdocuments::ast::Inline::Text("h".into()),
                ])]],
                rows: vec![vec![superdocuments::ast::Cell::text(vec![
                    superdocuments::ast::Inline::Text("v".into()),
                ])]],
                ..Default::default()
            }),
        ],
    };
    let document = from_ast(&doc);
    assert_eq!(validate(&document), Vec::<String>::new());
    assert!(document.texts.as_ref().unwrap().len() >= 4);
    assert_eq!(document.tables.as_ref().unwrap().len(), 1);
}

#[test]
fn graph_export_carries_pages_and_provenance() {
    use superdocuments::graph::{BBox, DocumentGraph, Page, Region, RegionKind, Source};
    let source = Source::External {
        description: "superdocuments".into(),
    };
    let mut graph = DocumentGraph::new();
    let mut page = Page::new(1, 612.0, 792.0);
    let mut heading = Region::new(RegionKind::Title, source.clone(), 0);
    heading.push_text("Heading");
    heading.bbox = Some(BBox::new(72.0, 700.0, 200.0, 20.0));
    let mut paragraph = Region::new(RegionKind::Paragraph, source, 1);
    paragraph.push_text("A paragraph.");
    paragraph.bbox = Some(BBox::new(72.0, 650.0, 300.0, 12.0));
    page.push_region(heading);
    page.push_region(paragraph);
    graph.push_page(page);

    let document = from_graph(&graph);
    assert_eq!(validate(&document), Vec::<String>::new());
    let pages = document.pages.as_ref().unwrap();
    assert_eq!(pages["1"].size.width, Some(612.0));
    assert_eq!(pages["1"].size.height, Some(792.0));
    let texts = document.texts.as_ref().unwrap();
    let first = &texts[0];
    let prov = first.get("prov").and_then(|p| p.as_array()).unwrap();
    assert_eq!(prov.len(), 1);
    assert_eq!(prov[0]["page_no"], 1);
    // The graph's lower-left box is flipped into docling's TOPLEFT origin.
    assert_eq!(prov[0]["bbox"]["coord_origin"], "TOPLEFT");
    assert_eq!(prov[0]["bbox"]["t"].as_f64(), Some(72.0));
}
