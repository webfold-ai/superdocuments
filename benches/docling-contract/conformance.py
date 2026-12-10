#!/usr/bin/env python3
"""Conformance receipt: does a superdocuments export load as a DoclingDocument?

For each fixture: run the `docling_export` example to get superdocuments'
DoclingDocument JSON and its direct Markdown, then

    DoclingDocument.model_validate_json(json)        # must raise zero errors
    DoclingDocument.export_to_markdown()              # docling-core's own exporter
    DoclingDocument.export_to_doctags()

and diff the two Markdown renderings. The diff rate is
`1 - difflib.SequenceMatcher(None, a, b).ratio()` over whitespace-normalised
text: 0.0 means identical, 1.0 means nothing in common.

Requires docling-core 2.110.0 (`pip install docling-core==2.110.0`).
Usage:
    python3 conformance.py --binary <checkout>/target/debug/examples/docling_export
"""

import argparse
import difflib
import json
import subprocess
import sys
from pathlib import Path

try:
    from docling_core.types.doc import DoclingDocument
except ImportError:  # pragma: no cover - the receipt is explicit about this
    sys.exit("docling-core is not installed: pip install docling-core==2.110.0")

FORMATS = [
    ("PDF", "borderless-table.pdf"),
    ("DOCX", "office/basic.docx"),
    ("PPTX", "office/basic.pptx"),
    ("XLSX", "office/basic.xlsx"),
    ("ODS", "office/basic.ods"),
    ("ODT", "office/basic.odt"),
    ("EPUB", "office/epub-percent-href.epub"),
    ("RTF", "office/rich.rtf"),
    ("LaTeX", "latex/article-basic.tex"),
]


def run(binary: Path, fixture: Path, markdown: bool = False) -> str:
    command = [str(binary), str(fixture)]
    if markdown:
        command.append("--markdown")
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode != 0:
        raise RuntimeError(
            f"{fixture.name} {'markdown' if markdown else 'docling'} failed: "
            f"{result.stderr.strip()[:500]}"
        )
    return result.stdout


def normalise(text: str) -> str:
    return " ".join(text.split())


def diff_rate(a: str, b: str) -> float:
    a, b = normalise(a), normalise(b)
    if not a and not b:
        return 0.0
    return round(1.0 - difflib.SequenceMatcher(None, a, b).ratio(), 4)


def main() -> int:
    here = Path(__file__).resolve().parent
    repo = here.parent.parent
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--binary",
        default=str(repo / "target" / "debug" / "examples" / "docling_export"),
    )
    parser.add_argument("--fixtures", default=str(repo / "tests" / "fixtures"))
    parser.add_argument("--out", default=str(here / "conformance-results.json"))
    args = parser.parse_args()

    binary = Path(args.binary)
    fixtures = Path(args.fixtures)
    if not binary.exists():
        sys.exit(f"missing {binary}: cargo build --example docling_export")

    rows = []
    failures = 0

    # The real docling fixture first: it proves the validator itself works.
    probe = here / "fixtures" / "docling-probe.json"
    if probe.exists():
        probe_doc = DoclingDocument.model_validate_json(probe.read_text())
        rows.append(
            {
                "format": "docling fixture",
                "fixture": probe.name,
                "errors": 0,
                "diff_rate": None,
                "doctags": probe_doc.export_to_doctags().strip().splitlines()[0],
            }
        )

    for fmt, relative in FORMATS:
        fixture = fixtures / relative
        if not fixture.exists():
            rows.append({"format": fmt, "fixture": relative, "errors": "missing fixture"})
            failures += 1
            continue
        try:
            docling_json = run(binary, fixture)
            direct_markdown = run(binary, fixture, markdown=True)
        except RuntimeError as error:
            rows.append({"format": fmt, "fixture": relative, "errors": str(error)})
            failures += 1
            continue
        try:
            document = DoclingDocument.model_validate_json(docling_json)
        except Exception as error:  # pydantic ValidationError
            rows.append(
                {
                    "format": fmt,
                    "fixture": relative,
                    "errors": str(error).splitlines()[0][:300],
                }
            )
            failures += 1
            continue
        docling_markdown = document.export_to_markdown()
        doctags = document.export_to_doctags()
        rows.append(
            {
                "format": fmt,
                "fixture": relative,
                "errors": 0,
                "diff_rate": diff_rate(direct_markdown, docling_markdown),
                "direct_chars": len(normalise(direct_markdown)),
                "docling_chars": len(normalise(docling_markdown)),
                "doctags_chars": len(doctags),
            }
        )

    Path(args.out).write_text(json.dumps(rows, indent=2) + "\n")

    print("| Format | Fixture | docling-core errors | Markdown diff rate |")
    print("|---|---|---|---|")
    for row in rows:
        rate = row.get("diff_rate")
        print(
            f"| {row['format']} | `{row['fixture']}` | {row['errors']} | "
            f"{'-' if rate is None else rate} |"
        )
    print(f"\nwrote {args.out}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
