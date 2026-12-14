window.SUPERDOCUMENTS_CATALOGUE = {
  "crate": "superdocuments",
  "options": [
    {
      "choices": [
        {
          "rust": "Output::Markdown",
          "value": "markdown"
        },
        {
          "rust": "Output::DoclingJson",
          "value": "docling-json"
        },
        {
          "rust": "Output::Doctags",
          "value": "doctags"
        }
      ],
      "default": "markdown",
      "doc": "Output form: Markdown, the DoclingDocument JSON, or Doctags.",
      "flag": "output",
      "kind": "choice",
      "name": "output",
      "rust_default": "Output::Markdown",
      "rust_template": "Output::{}"
    },
    {
      "choices": [],
      "default": "false",
      "doc": "Pretty-print the DoclingDocument JSON (ignored for Markdown and Doctags).",
      "flag": "pretty",
      "kind": "bool",
      "name": "pretty",
      "rust_default": "false",
      "rust_template": "{}"
    },
    {
      "choices": [],
      "default": "false",
      "doc": "For PDFs, fall back to Tesseract OCR on pages with no text layer.",
      "flag": "ocr",
      "kind": "bool",
      "name": "ocr",
      "rust_default": "false",
      "rust_template": "{}"
    },
    {
      "choices": [],
      "default": "eng",
      "doc": "Tesseract language codes, e.g. eng or eng+deu.",
      "flag": "ocr-languages",
      "kind": "text",
      "name": "ocr_languages",
      "rust_default": "\"eng\".to_string()",
      "rust_template": "{}"
    },
    {
      "choices": [],
      "default": "20",
      "doc": "Maximum pages to OCR, 1 to 2000.",
      "flag": "ocr-max-pages",
      "kind": "number",
      "name": "ocr_max_pages",
      "rust_default": "20",
      "rust_template": "{}"
    },
    {
      "choices": [],
      "default": "120",
      "doc": "Shared wall-clock budget for rendering and OCR, in seconds.",
      "flag": "ocr-timeout-secs",
      "kind": "number",
      "name": "ocr_timeout_secs",
      "rust_default": "120",
      "rust_template": "{}"
    },
    {
      "choices": [],
      "default": "1",
      "doc": "Tesseract processes run at once, 1 to 16.",
      "flag": "ocr-workers",
      "kind": "number",
      "name": "ocr_workers",
      "rust_default": "1",
      "rust_template": "{}"
    },
    {
      "choices": [],
      "default": "none",
      "doc": "Override the input extension when the file name has none or is misleading.",
      "flag": "extension",
      "kind": "text",
      "name": "extension",
      "rust_default": "None",
      "rust_template": "Some({}.to_string())"
    }
  ],
  "serve_api": false,
  "starting_points": [
    {
      "class": "reports and office documents",
      "expect_contains": "Rich",
      "fixture": "tests/fixtures/office/rich.docx",
      "options": {
        "extension": "none",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "output": "markdown",
        "pretty": "false"
      },
      "requires": [],
      "why": "A Word document is read natively; Markdown keeps its headings and tables."
    },
    {
      "class": "slides",
      "expect_contains": "#",
      "fixture": "tests/fixtures/office/basic.pptx",
      "options": {
        "extension": "none",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "output": "markdown",
        "pretty": "false"
      },
      "requires": [],
      "why": "PPTX slides become one Markdown section per slide."
    },
    {
      "class": "spreadsheets",
      "expect_contains": "|",
      "fixture": "tests/fixtures/office/basic.xlsx",
      "options": {
        "extension": "none",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "output": "markdown",
        "pretty": "false"
      },
      "requires": [],
      "why": "XLSX sheets become Markdown tables."
    },
    {
      "class": "papers and math",
      "expect_contains": "#",
      "fixture": "tests/fixtures/latex/paper-short.tex",
      "options": {
        "extension": "none",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "output": "markdown",
        "pretty": "false"
      },
      "requires": [],
      "why": "A LaTeX project is read with its \\input files and bibliography."
    },
    {
      "class": "scanned PDFs",
      "expect_contains": "Scanned fixture: OCR works.",
      "fixture": "tests/fixtures/scanned-text.pdf",
      "options": {
        "extension": "none",
        "ocr": "true",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "output": "markdown",
        "pretty": "false"
      },
      "requires": [
        "tesseract"
      ],
      "why": "A PDF with no text layer needs the OCR fallback and its page limit."
    },
    {
      "class": "mixed native and scanned PDFs",
      "expect_contains": "",
      "fixture": "tests/fixtures/mixed-native-and-scanned.pdf",
      "options": {
        "extension": "none",
        "ocr": "true",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "output": "markdown",
        "pretty": "false"
      },
      "requires": [
        "tesseract"
      ],
      "why": "Native text is kept and only the scanned pages go through OCR."
    },
    {
      "class": "structured export",
      "expect_contains": "\"schema_name\"",
      "fixture": "tests/fixtures/office/basic.docx",
      "options": {
        "extension": "none",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "output": "docling-json",
        "pretty": "true"
      },
      "requires": [],
      "why": "The DoclingDocument JSON is what a downstream tool reads; pretty-print it while inspecting."
    },
    {
      "class": "ebooks",
      "expect_contains": "#",
      "fixture": "tests/fixtures/office/epub-percent-href.epub",
      "options": {
        "extension": "none",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "output": "markdown",
        "pretty": "false"
      },
      "requires": [],
      "why": "EPUB is read natively as Markdown."
    },
    {
      "class": "rich text",
      "expect_contains": "#",
      "fixture": "tests/fixtures/office/rich.rtf",
      "options": {
        "extension": "none",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "output": "markdown",
        "pretty": "false"
      },
      "requires": [],
      "why": "RTF is read natively; no extra options are needed."
    }
  ],
  "version": "0.10.0"
}
;
