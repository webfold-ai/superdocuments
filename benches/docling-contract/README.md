# The DoclingDocument contract

This directory is the source of truth for superdocuments' DoclingDocument export.
It commits the contract's JSON Schema, the closed label vocabularies, the
generator that turns the schema into Rust types, and the conformance receipt.

## Provenance

| File | What it is | How it was produced |
|---|---|---|
| `doclingdocument.schema.json` | `DoclingDocument` 1.13.0 JSON Schema (70,673 bytes of JSON) | `DoclingDocument.model_json_schema()` from docling-core 2.110.0 (PyPI, MIT), dumped with `json.dumps(schema, indent=2, sort_keys=True)` |
| `labels.txt` | the closed `DocItemLabel` set, one value per line | `docling_core.types.doc.labels.DocItemLabel` |
| `group-labels.txt` | the closed `GroupLabel` set, one value per line | `docling_core.types.doc.labels.GroupLabel` |
| `fixtures/docling-probe.json` | a real `DoclingDocument` written by docling-core | produced by docling; used as the first round-trip fixture |
| `conformance-results.json` | the measured receipt below | `conformance.py` |

The schema is a factual interface, not docling's implementation: it is committed
here with its version, and docling-core is attributed in
[`THIRD-PARTY-LICENSES.md`](../../THIRD-PARTY-LICENSES.md). The crate does not
depend on docling, Python or anything from its runtime.

### Regenerating the schema and the label lists

In a virtual environment with docling-core 2.110.0 installed:

```sh
python3 -m venv .venv
.venv/bin/pip install docling-core==2.110.0

.venv/bin/python - <<'PY' > doclingdocument.schema.json
import json
from docling_core.types.doc import DoclingDocument
print(json.dumps(DoclingDocument.model_json_schema(), indent=2, sort_keys=True))
PY

.venv/bin/python - <<'PY' > labels.txt
from docling_core.types.doc.labels import DocItemLabel
print("\n".join(label.value for label in DocItemLabel))
PY

.venv/bin/python - <<'PY' > group-labels.txt
from docling_core.types.doc.labels import GroupLabel
print("\n".join(label.value for label in GroupLabel))
PY
```

### Regenerating the Rust types

`generate_rust.py` reads the committed schema and writes
`src/docling/types.rs`:

```sh
python3 generate_rust.py
```

It is a one-shot generator, not a build step: the output is committed and
reviewed. Every field the schema does not mark required becomes `Option<T>` with
`skip_serializing_if`, so a document written by docling-core deserialises and
re-serialises to the same JSON value (key order aside).

## Conformance receipt

A superdocuments document validates as a DoclingDocument 1.13.0 against
docling-core 2.110.0. The command, from a built checkout:

```sh
cargo build --example docling_export
python3 benches/docling-contract/conformance.py --binary target/debug/examples/docling_export
```

For each fixture it runs superdocuments -> DoclingDocument JSON, loads that file
with `DoclingDocument.model_validate_json` from real docling-core, exports
Markdown and Doctags through docling-core's own exporters, and diffs the two
Markdown renderings. The diff rate is `1 - SequenceMatcher(...).ratio()` over
whitespace-normalised text: 0.0 is identical, 1.0 is nothing in common.

| Format | Fixture | docling-core 2.110.0 errors | Markdown diff rate |
|---|---|---|---|
| docling fixture | `docling-probe.json` | 0 | - |
| PDF | `borderless-table.pdf` | 0 | 0.497 |
| DOCX | `office/basic.docx` | 0 | 0.2731 |
| PPTX | `office/basic.pptx` | 0 | 0.1096 |
| XLSX | `office/basic.xlsx` | 0 | 0.2885 |
| ODS | `office/basic.ods` | 0 | 0.2885 |
| ODT | `office/basic.odt` | 0 | 0.2036 |
| EPUB | `office/epub-percent-href.epub` | 0 | 0.2361 |
| RTF | `office/rich.rtf` | 0 | 0.1762 |
| LaTeX | `latex/article-basic.tex` | 0 | 0.2275 |

The fixtures are the public corpus in `tests/fixtures/` (the repository's
document fixtures live there; `benches/` holds the benchmark harnesses).

### Why the Markdown renderings differ

The diff rate measures two Markdown renderers, not whether structure survived --
the validation column is the structural result, and it is zero errors everywhere.
The known renderer differences are:

* **Heading depth.** docling-core reserves `#` for a `title` item and renders a
  level-1 `section_header` as `##`, so every heading shifts one level.
* **Entities.** docling-core's Markdown exporter escapes `&`, `<` and `>` as
  HTML entities; superdocuments' direct Markdown leaves them literal.
* **Inline formatting.** The exporter flattens inline runs to plain text.
  Docling represents bold and italic as separate text items carrying
  `formatting`; superdocuments does not split runs yet, so `**bold**` and
  `*italic*` markers disappear from the re-export.
* **Tables and lists.** docling-core re-renders tables with padded columns and
  its own pipe escaping, and normalises list markers.
* **Frontmatter.** The Markdown reader keeps YAML frontmatter separately; the
  exporter does not turn it into a `title` item, so a document title in
  frontmatter is not in the re-export.

## Geometry

PDF exports go through `graph::DocumentGraph`, which carries page sizes and
region bounding boxes: `pages` has one entry per page and every region with a box
gets `prov` (page number + bbox, flipped from PDF lower-left origin into
docling's default TOPLEFT). Office formats and the Markdown path have no
geometry, so their `prov` is empty and `pages` is absent -- by construction, not
by omission.

## Known gaps

* Facet derives are not applied to the generated types. The contract has open
  JSON unions (`serde_json::Value`: heterogeneous annotation arrays, free-form
  maps and untyped numeric arrays) and `facet` 0.50 has no `Facet` impl for
  `serde_json::Value`; a `facet-value` integration or a generated Facet-only
  subset is needed before lane I can consume these types through Facet.
* The `texts` and `groups` arrays keep `serde_json::Value` entries because each
  is a union of several item types with overlapping fields. The item structs
  (`TextItem`, `SectionHeaderItem`, `ListItem`, ...) are generated and usable
  when building a document; the union itself is not narrowed.
