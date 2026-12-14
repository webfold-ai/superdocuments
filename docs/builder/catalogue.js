window.SUPERDOCUMENTS_CATALOGUE = {
  "crate": "superdocuments",
  "version": "0.9.1",
  "serve_api": false,
  "options": [
    {
      "name": "output",
      "flag": "output",
      "kind": "choice",
      "default": "markdown",
      "rust_default": "Output::Markdown",
      "rust_template": "Output::{}",
      "doc": "Output form: Markdown, the DoclingDocument JSON, or Doctags.",
      "choices": [
        {
          "value": "markdown",
          "rust": "Output::Markdown"
        },
        {
          "value": "docling-json",
          "rust": "Output::DoclingJson"
        },
        {
          "value": "doctags",
          "rust": "Output::Doctags"
        }
      ]
    },
    {
      "name": "pretty",
      "flag": "pretty",
      "kind": "bool",
      "default": "false",
      "rust_default": "false",
      "rust_template": "{}",
      "doc": "Pretty-print the DoclingDocument JSON (ignored for Markdown and Doctags).",
      "choices": []
    },
    {
      "name": "ocr",
      "flag": "ocr",
      "kind": "bool",
      "default": "false",
      "rust_default": "false",
      "rust_template": "{}",
      "doc": "For PDFs, fall back to Tesseract OCR on pages with no text layer.",
      "choices": []
    },
    {
      "name": "ocr_languages",
      "flag": "ocr-languages",
      "kind": "text",
      "default": "eng",
      "rust_default": "\"eng\".to_string()",
      "rust_template": "{}",
      "doc": "Tesseract language codes, e.g. eng or eng+deu.",
      "choices": []
    },
    {
      "name": "ocr_max_pages",
      "flag": "ocr-max-pages",
      "kind": "number",
      "default": "20",
      "rust_default": "20",
      "rust_template": "{}",
      "doc": "Maximum pages to OCR, 1 to 2000.",
      "choices": []
    },
    {
      "name": "ocr_timeout_secs",
      "flag": "ocr-timeout-secs",
      "kind": "number",
      "default": "120",
      "rust_default": "120",
      "rust_template": "{}",
      "doc": "Shared wall-clock budget for rendering and OCR, in seconds.",
      "choices": []
    },
    {
      "name": "ocr_workers",
      "flag": "ocr-workers",
      "kind": "number",
      "default": "1",
      "rust_default": "1",
      "rust_template": "{}",
      "doc": "Tesseract processes run at once, 1 to 16.",
      "choices": []
    },
    {
      "name": "extension",
      "flag": "extension",
      "kind": "text",
      "default": "none",
      "rust_default": "None",
      "rust_template": "Some({}.to_string())",
      "doc": "Override the input extension when the file name has none or is misleading.",
      "choices": []
    }
  ],
  "starting_points": [
    {
      "class": "reports and office documents",
      "why": "A Word document is read natively; Markdown keeps its headings and tables.",
      "fixture": "tests/fixtures/office/rich.docx",
      "options": {
        "output": "markdown",
        "pretty": "false",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "extension": "none"
      },
      "expect_contains": "Rich",
      "requires": []
    },
    {
      "class": "slides",
      "why": "PPTX slides become one Markdown section per slide.",
      "fixture": "tests/fixtures/office/basic.pptx",
      "options": {
        "output": "markdown",
        "pretty": "false",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "extension": "none"
      },
      "expect_contains": "#",
      "requires": []
    },
    {
      "class": "spreadsheets",
      "why": "XLSX sheets become Markdown tables.",
      "fixture": "tests/fixtures/office/basic.xlsx",
      "options": {
        "output": "markdown",
        "pretty": "false",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "extension": "none"
      },
      "expect_contains": "|",
      "requires": []
    },
    {
      "class": "papers and math",
      "why": "A LaTeX project is read with its \\input files and bibliography.",
      "fixture": "tests/fixtures/latex/paper-short.tex",
      "options": {
        "output": "markdown",
        "pretty": "false",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "extension": "none"
      },
      "expect_contains": "#",
      "requires": []
    },
    {
      "class": "scanned PDFs",
      "why": "A PDF with no text layer needs the OCR fallback and its page limit.",
      "fixture": "tests/fixtures/scanned-text.pdf",
      "options": {
        "output": "markdown",
        "pretty": "false",
        "ocr": "true",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "extension": "none"
      },
      "expect_contains": "Scanned fixture: OCR works.",
      "requires": [
        "tesseract"
      ]
    },
    {
      "class": "mixed native and scanned PDFs",
      "why": "Native text is kept and only the scanned pages go through OCR.",
      "fixture": "tests/fixtures/mixed-native-and-scanned.pdf",
      "options": {
        "output": "markdown",
        "pretty": "false",
        "ocr": "true",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "extension": "none"
      },
      "expect_contains": "",
      "requires": [
        "tesseract"
      ]
    },
    {
      "class": "structured export",
      "why": "The DoclingDocument JSON is what a downstream tool reads; pretty-print it while inspecting.",
      "fixture": "tests/fixtures/office/basic.docx",
      "options": {
        "output": "docling-json",
        "pretty": "true",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "extension": "none"
      },
      "expect_contains": "\"schema_name\"",
      "requires": []
    },
    {
      "class": "ebooks",
      "why": "EPUB is read natively as Markdown.",
      "fixture": "tests/fixtures/office/epub-percent-href.epub",
      "options": {
        "output": "markdown",
        "pretty": "false",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "extension": "none"
      },
      "expect_contains": "#",
      "requires": []
    },
    {
      "class": "rich text",
      "why": "RTF is read natively; no extra options are needed.",
      "fixture": "tests/fixtures/office/rich.rtf",
      "options": {
        "output": "markdown",
        "pretty": "false",
        "ocr": "false",
        "ocr_languages": "eng",
        "ocr_max_pages": "20",
        "ocr_timeout_secs": "120",
        "ocr_workers": "1",
        "extension": "none"
      },
      "expect_contains": "#",
      "requires": []
    }
  ]
};
