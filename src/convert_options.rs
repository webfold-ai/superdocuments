//! The typed convert options: one struct that the CLI, the Rust API and the
//! browser config builder all read.
//!
//! The struct is declared once, in the [`define_convert_options`] invocation at
//! the bottom of this file. The same declaration produces:
//!
//! - the `ConvertOptions` struct and its `Default`,
//! - the option catalogue (`ConvertOptions::fields`) that the browser builder
//!   renders, with each option's flag, kind, default and one-line description,
//! - the CLI setter (`ConvertOptions::set`) used by `src/bin/superdocuments.rs`.
//!
//! Adding an option is therefore one edit, and `tests/config_builder.rs` fails
//! when the committed builder catalogue is not regenerated, so an option cannot
//! exist in the code and be missing from the builder.

use std::fmt;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use serde_json::{json, Value};

/// The output form of a conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// The Markdown projection of the document.
    Markdown,
    /// The DoclingDocument contract as JSON.
    DoclingJson,
    /// The DoclingDocument contract as the linear Doctags form.
    Doctags,
}

impl Output {
    /// Every output, in catalogue order.
    pub const ALL: [Output; 3] = [Output::Markdown, Output::DoclingJson, Output::Doctags];

    /// The catalogue value of this output.
    pub fn as_str(self) -> &'static str {
        match self {
            Output::Markdown => "markdown",
            Output::DoclingJson => "docling-json",
            Output::Doctags => "doctags",
        }
    }

    /// The Rust expression that names this output.
    pub fn rust_expr(self) -> &'static str {
        match self {
            Output::Markdown => "Output::Markdown",
            Output::DoclingJson => "Output::DoclingJson",
            Output::Doctags => "Output::Doctags",
        }
    }
}

impl fmt::Display for Output {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Output {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "markdown" | "md" => Ok(Output::Markdown),
            "docling-json" | "json" => Ok(Output::DoclingJson),
            "doctags" => Ok(Output::Doctags),
            other => Err(format!(
                "unknown output {other:?} (expected markdown, docling-json or doctags)"
            )),
        }
    }
}

/// One selectable value of a choice option, with the Rust expression it maps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// The value written on the command line and in the catalogue.
    pub value: &'static str,
    /// The equivalent Rust expression.
    pub rust: &'static str,
}

/// What kind of input an option takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// A switch: `--flag` (or `--flag=false`).
    Bool,
    /// Free text.
    Text,
    /// A non-negative integer.
    Number,
    /// One of a fixed set of values.
    Choice(&'static [Choice]),
}

/// One option as the builder and the CLI see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSpec {
    /// The Rust field name, also the CLI flag without `--`.
    pub name: &'static str,
    /// The CLI flag.
    pub flag: &'static str,
    /// What kind of input the option takes.
    pub kind: FieldKind,
    /// The default, rendered as text.
    pub default: String,
    /// The default as a Rust expression.
    pub rust_default: String,
    /// One line on what the option does.
    pub doc: &'static str,
    /// For non-choice options: a Rust template where `{}` is the chosen value.
    pub rust_template: &'static str,
}

impl FieldSpec {
    /// The catalogue values of a choice option.
    pub fn choices(&self) -> &'static [Choice] {
        match self.kind {
            FieldKind::Choice(choices) => choices,
            _ => &[],
        }
    }
}

/// The value conversions the catalogue and the CLI need for each option type.
pub trait OptionValue: Sized {
    /// Parse a command-line or form value.
    fn parse(value: &str) -> Result<Self, String>;
    /// Render the value for the catalogue.
    fn render(&self) -> String;
    /// Render the value as a Rust expression.
    fn rust(&self) -> String;
}

impl OptionValue for bool {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "" | "true" | "1" | "yes" | "on" => Ok(true),
            "false" | "0" | "no" | "off" => Ok(false),
            other => Err(format!("expected a boolean, got {other:?}")),
        }
    }

    fn render(&self) -> String {
        self.to_string()
    }

    fn rust(&self) -> String {
        self.to_string()
    }
}

impl OptionValue for u32 {
    fn parse(value: &str) -> Result<Self, String> {
        value
            .parse()
            .map_err(|e| format!("expected a number, got {value:?}: {e}"))
    }

    fn render(&self) -> String {
        self.to_string()
    }

    fn rust(&self) -> String {
        self.to_string()
    }
}

impl OptionValue for u64 {
    fn parse(value: &str) -> Result<Self, String> {
        value
            .parse()
            .map_err(|e| format!("expected a number, got {value:?}: {e}"))
    }

    fn render(&self) -> String {
        self.to_string()
    }

    fn rust(&self) -> String {
        self.to_string()
    }
}

impl OptionValue for String {
    fn parse(value: &str) -> Result<Self, String> {
        Ok(value.to_string())
    }

    fn render(&self) -> String {
        self.clone()
    }

    fn rust(&self) -> String {
        format!("{self:?}.to_string()")
    }
}

impl OptionValue for Option<String> {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "" | "none" => Ok(None),
            other => Ok(Some(other.to_string())),
        }
    }

    fn render(&self) -> String {
        self.clone().unwrap_or_else(|| "none".to_string())
    }

    fn rust(&self) -> String {
        match self {
            Some(value) => format!("Some({value:?}.to_string())"),
            None => "None".to_string(),
        }
    }
}

impl OptionValue for Output {
    fn parse(value: &str) -> Result<Self, String> {
        Output::from_str(value)
    }

    fn render(&self) -> String {
        self.as_str().to_string()
    }

    fn rust(&self) -> String {
        self.rust_expr().to_string()
    }
}

const OUTPUT_CHOICES: &[Choice] = &[
    Choice {
        value: "markdown",
        rust: "Output::Markdown",
    },
    Choice {
        value: "docling-json",
        rust: "Output::DoclingJson",
    },
    Choice {
        value: "doctags",
        rust: "Output::Doctags",
    },
];

/// A document class with a sensible starting point, verified against a fixture.
#[derive(Debug, Clone)]
pub struct StartingPoint {
    /// The document class, as the builder labels it.
    pub class: &'static str,
    /// Why these choices suit the class.
    pub why: &'static str,
    /// The fixture the row is verified against.
    pub fixture: &'static str,
    /// The options the row applies.
    pub options: ConvertOptions,
    /// A string the fixture's output must contain.
    pub expect_contains: &'static str,
    /// Programs the fixture needs on `PATH` (for example `tesseract`).
    pub requires: &'static [&'static str],
}

/// Whether an HTTP serve contract exists to render. Item 370 defines it; until
/// then the builder shows no serve request rather than inventing one.
pub const SERVE_API_AVAILABLE: bool = false;

/// The serve request for these options, once item 370 defines the API.
///
/// Deliberately `None` today: there is no serve contract in this crate, and the
/// builder must not invent one. When the serve API lands, this returns its
/// request body and the builder's serve pane starts rendering.
pub fn serve_request(_options: &ConvertOptions) -> Option<Value> {
    None
}

/// The OCR limits for a PDF conversion.
fn ocr_options(options: &ConvertOptions) -> crate::pdf::OcrOptions {
    crate::pdf::OcrOptions {
        languages: options.ocr_languages.clone(),
        max_pages: options.ocr_max_pages,
        // Kept for callers of the old rasteriser; the OCR path no longer scales.
        max_image_dimension: 2_400,
        timeout: Duration::from_secs(options.ocr_timeout_secs),
        workers: options.ocr_workers,
        config: crate::pdf::OcrConfig::default(),
    }
}

/// Convert one file with the given options, returning the rendered text.
pub fn convert_path_with(options: &ConvertOptions, path: &Path) -> Result<String, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    convert_bytes_with(options, path, &data)
}

/// Convert in-memory bytes with the given options. `path` names the file for
/// extension detection, PDF OCR and provenance.
pub fn convert_bytes_with(
    options: &ConvertOptions,
    path: &Path,
    data: &[u8],
) -> Result<String, String> {
    let extension = options
        .extension
        .clone()
        .or_else(|| {
            path.extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
        })
        .ok_or_else(|| "missing document extension (pass --extension)".to_string())?;

    match options.output {
        Output::Markdown => {
            if extension == "pdf" {
                if options.ocr {
                    crate::pdf::extract_bytes_with_ocr_options(path, data, &ocr_options(options))
                        .map_err(|e| e.to_string())
                } else {
                    crate::pdf::extract_markdown(data).map_err(|e| e.to_string())
                }
            } else if options.ocr && matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                crate::pdf::ocr_image_bytes(data, &ocr_options(options)).map_err(|e| e.to_string())
            } else if options.extension.is_none()
                && matches!(extension.as_str(), "tex" | "latex" | "ltx")
            {
                // A LaTeX project reads its own \input files and bibliography.
                crate::document::convert_path(path)
            } else {
                crate::document::convert_bytes(&extension, data)
            }
        }
        Output::DoclingJson | Output::Doctags => docling_output(options, path, data, &extension),
    }
}

#[cfg(feature = "docling")]
fn docling_output(
    options: &ConvertOptions,
    path: &Path,
    data: &[u8],
    extension: &str,
) -> Result<String, String> {
    let document = if extension == "pdf" {
        if options.ocr {
            let markdown =
                crate::pdf::extract_bytes_with_ocr_options(path, data, &ocr_options(options))
                    .map_err(|e| e.to_string())?;
            crate::docling::from_markdown(&markdown)
        } else {
            crate::docling::convert_path(path)?
        }
    } else {
        crate::docling::convert_path(path)?
    };
    match options.output {
        Output::DoclingJson => {
            if options.pretty {
                Ok(document.to_json_pretty())
            } else {
                Ok(document.to_json())
            }
        }
        Output::Doctags => Ok(document.export_to_doctags()),
        Output::Markdown => unreachable!("caller handles Markdown"),
    }
}

#[cfg(not(feature = "docling"))]
fn docling_output(
    _options: &ConvertOptions,
    _path: &Path,
    _data: &[u8],
    _extension: &str,
) -> Result<String, String> {
    Err("this build has the docling feature disabled; only --output markdown is available".into())
}

/// The starting points, one per document class.
pub fn starting_points() -> Vec<StartingPoint> {
    vec![
        StartingPoint {
            class: "reports and office documents",
            why: "A Word document is read natively; Markdown keeps its headings and tables.",
            fixture: "tests/fixtures/office/rich.docx",
            options: ConvertOptions::default(),
            expect_contains: "Rich",
            requires: &[],
        },
        StartingPoint {
            class: "slides",
            why: "PPTX slides become one Markdown section per slide.",
            fixture: "tests/fixtures/office/basic.pptx",
            options: ConvertOptions::default(),
            expect_contains: "#",
            requires: &[],
        },
        StartingPoint {
            class: "spreadsheets",
            why: "XLSX sheets become Markdown tables.",
            fixture: "tests/fixtures/office/basic.xlsx",
            options: ConvertOptions::default(),
            expect_contains: "|",
            requires: &[],
        },
        StartingPoint {
            class: "papers and math",
            why: "A LaTeX project is read with its \\input files and bibliography.",
            fixture: "tests/fixtures/latex/paper-short.tex",
            options: ConvertOptions::default(),
            expect_contains: "#",
            requires: &[],
        },
        StartingPoint {
            class: "scanned PDFs",
            why: "A PDF with no text layer needs the OCR fallback and its page limit.",
            fixture: "tests/fixtures/scanned-text.pdf",
            options: ConvertOptions {
                ocr: true,
                ocr_max_pages: 20,
                ..ConvertOptions::default()
            },
            expect_contains: "Scanned fixture: OCR works.",
            requires: &["tesseract"],
        },
        StartingPoint {
            class: "mixed native and scanned PDFs",
            why: "Native text is kept and only the scanned pages go through OCR.",
            fixture: "tests/fixtures/mixed-native-and-scanned.pdf",
            options: ConvertOptions {
                ocr: true,
                ocr_max_pages: 20,
                ..ConvertOptions::default()
            },
            expect_contains: "",
            requires: &["tesseract"],
        },
        StartingPoint {
            class: "structured export",
            why: "The DoclingDocument JSON is what a downstream tool reads; pretty-print it while inspecting.",
            fixture: "tests/fixtures/office/basic.docx",
            options: ConvertOptions {
                output: Output::DoclingJson,
                pretty: true,
                ..ConvertOptions::default()
            },
            expect_contains: "\"schema_name\"",
            requires: &[],
        },
        StartingPoint {
            class: "ebooks",
            why: "EPUB is read natively as Markdown.",
            fixture: "tests/fixtures/office/epub-percent-href.epub",
            options: ConvertOptions::default(),
            expect_contains: "#",
            requires: &[],
        },
        StartingPoint {
            class: "rich text",
            why: "RTF is read natively; no extra options are needed.",
            fixture: "tests/fixtures/office/rich.rtf",
            options: ConvertOptions::default(),
            expect_contains: "#",
            requires: &[],
        },
    ]
}

/// The whole builder catalogue, derived from the options struct.
pub fn catalogue() -> Value {
    let options: Vec<Value> = ConvertOptions::fields()
        .iter()
        .map(|field| {
            let choices: Vec<Value> = field
                .choices()
                .iter()
                .map(|choice| json!({ "value": choice.value, "rust": choice.rust }))
                .collect();
            let kind = match field.kind {
                FieldKind::Bool => "bool",
                FieldKind::Text => "text",
                FieldKind::Number => "number",
                FieldKind::Choice(_) => "choice",
            };
            json!({
                "name": field.name,
                "flag": field.flag,
                "kind": kind,
                "default": field.default,
                "rust_default": field.rust_default,
                "rust_template": field.rust_template,
                "doc": field.doc,
                "choices": choices,
            })
        })
        .collect();
    let starting_points: Vec<Value> = starting_points()
        .iter()
        .map(|point| {
            let values: serde_json::Map<String, Value> = ConvertOptions::fields()
                .iter()
                .map(|field| {
                    let value = point
                        .options
                        .get(field.name)
                        .unwrap_or_else(|| field.default.clone());
                    (field.name.to_string(), Value::String(value))
                })
                .collect();
            json!({
                "class": point.class,
                "why": point.why,
                "fixture": point.fixture,
                "options": values,
                "expect_contains": point.expect_contains,
                "requires": point.requires,
            })
        })
        .collect();
    json!({
        "crate": env!("CARGO_PKG_NAME"),
        "version": env!("CARGO_PKG_VERSION"),
        "serve_api": SERVE_API_AVAILABLE,
        "options": options,
        "starting_points": starting_points,
    })
}

macro_rules! define_convert_options {
    ( $( $field:ident : $ty:ty = $default:expr, $flag:literal, $kind:expr, $doc:literal, $rust:literal ; )+ ) => {
        /// Every option of a conversion, with its default.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct ConvertOptions {
            $( pub $field: $ty, )+
        }

        impl Default for ConvertOptions {
            fn default() -> Self {
                Self { $( $field: $default, )+ }
            }
        }

        impl ConvertOptions {
            /// One spec per option, in declaration order.
            pub fn fields() -> Vec<FieldSpec> {
                vec![ $(
                    FieldSpec {
                        name: stringify!($field),
                        flag: $flag,
                        kind: $kind,
                        default: <$ty as OptionValue>::render(&$default),
                        rust_default: <$ty as OptionValue>::rust(&$default),
                        doc: $doc,
                        rust_template: $rust,
                    },
                )+ ]
            }

            /// Set one option by field name, as the CLI does.
            pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
                match name {
                    $( stringify!($field) => {
                        self.$field = <$ty as OptionValue>::parse(value)?;
                    } )+
                    other => return Err(format!("unknown option: {other}")),
                }
                Ok(())
            }

            /// Read one option by field name.
            pub fn get(&self, name: &str) -> Option<String> {
                match name {
                    $( stringify!($field) => Some(<$ty as OptionValue>::render(&self.$field)), )+
                    _ => None,
                }
            }
        }
    };
}

define_convert_options! {
    output: Output = Output::Markdown, "output", FieldKind::Choice(OUTPUT_CHOICES), "Output form: Markdown, the DoclingDocument JSON, or Doctags.", "Output::{}";
    pretty: bool = false, "pretty", FieldKind::Bool, "Pretty-print the DoclingDocument JSON (ignored for Markdown and Doctags).", "{}";
    ocr: bool = false, "ocr", FieldKind::Bool, "For PDFs, fall back to Tesseract OCR on pages with no text layer.", "{}";
    ocr_languages: String = "eng".to_string(), "ocr-languages", FieldKind::Text, "Tesseract language codes, e.g. eng or eng+deu.", "{}";
    ocr_max_pages: u32 = 20, "ocr-max-pages", FieldKind::Number, "Maximum pages to OCR, 1 to 2000.", "{}";
    ocr_timeout_secs: u64 = 120, "ocr-timeout-secs", FieldKind::Number, "Shared wall-clock budget for rendering and OCR, in seconds.", "{}";
    ocr_workers: u32 = 1, "ocr-workers", FieldKind::Number, "Tesseract processes run at once, 1 to 16.", "{}";
    extension: Option<String> = None, "extension", FieldKind::Text, "Override the input extension when the file name has none or is misleading.", "Some({}.to_string())";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_output_appears_in_the_choice_catalogue() {
        let field = ConvertOptions::fields()
            .into_iter()
            .find(|field| field.name == "output")
            .expect("output field");
        for output in Output::ALL {
            assert!(
                field
                    .choices()
                    .iter()
                    .any(|choice| choice.value == output.as_str()),
                "{} missing from the catalogue",
                output.as_str()
            );
            assert_eq!(
                field
                    .choices()
                    .iter()
                    .find(|choice| choice.value == output.as_str())
                    .map(|choice| choice.rust),
                Some(output.rust_expr())
            );
        }
    }

    #[test]
    fn defaults_round_trip_through_set_and_get() {
        let fields = ConvertOptions::fields();
        for field in &fields {
            let mut options = ConvertOptions::default();
            let default = options.get(field.name).expect("get default");
            options.set(field.name, &default).expect("set default");
            assert_eq!(options.get(field.name).as_deref(), Some(default.as_str()));
            assert_eq!(field.default, default);
        }
    }

    #[test]
    fn unknown_option_is_an_error() {
        let mut options = ConvertOptions::default();
        assert!(options.set("not_an_option", "1").is_err());
    }

    #[test]
    fn serve_request_is_absent_until_item_370_lands() {
        assert!(serve_request(&ConvertOptions::default()).is_none());
    }
}
