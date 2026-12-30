//! The contract test: for every fixture in the repo's test fixtures and every
//! output format main serves, the service's response body equals the library's
//! in-process render byte for byte.
//!
//! One exception is measured, not assumed: the PDF DoclingDocument JSON's
//! geometry (`bbox`) is not byte-stable in this library - the same PDF renders
//! different bboxes across repeated calls, with and without the service. Those
//! cases are compared with every `bbox` removed, and the rest of the document
//! (text, labels, spans, structure, provenance) must still be identical. Every
//! other fixture/format pair is a plain byte comparison.
#![cfg(feature = "serve")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use superdocuments::convert_options::{convert_bytes_with, ConvertOptions, Output};
use superdocuments::serve::chunk::StubChunker;
use superdocuments::serve::convert::{convert_document, ConvertOptionsSpec, DocumentInput};
use superdocuments::serve::settings::Settings;
use superdocuments::serve::{AppState, Engine};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn all_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
    {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            all_files(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

fn state() -> Arc<AppState> {
    let settings = Settings {
        allow_anonymous: true,
        allowed_file_roots: vec![fixtures()],
        ..Settings::default()
    };
    let engine = Engine::with_chunker(&settings, Arc::new(StubChunker)).expect("engine");
    AppState::new(settings, engine)
}

fn spec(output: Output) -> ConvertOptionsSpec {
    ConvertOptionsSpec {
        output: Some(output.as_str().to_string()),
        ..ConvertOptionsSpec::default()
    }
}

fn library_render(path: &Path, bytes: &[u8], output: Output) -> Result<String, String> {
    convert_bytes_with(
        &ConvertOptions {
            output,
            ..ConvertOptions::default()
        },
        path,
        bytes,
    )
}

fn service_render(
    state: &Arc<AppState>,
    path: &Path,
    bytes: &[u8],
    output: Output,
) -> Result<String, superdocuments::serve::error::ApiError> {
    convert_document(
        state,
        DocumentInput {
            bytes: bytes.to_vec(),
            filename: path.to_string_lossy().into_owned(),
            source_kind: "file",
        },
        &spec(output),
    )
    .map(|conversion| conversion.body)
}

/// Remove every `bbox` object, recursively, and re-serialise canonically.
fn without_bbox(json: &str) -> Option<String> {
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                map.remove("bbox");
                for child in map.values_mut() {
                    strip(child);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    strip(item);
                }
            }
            _ => {}
        }
    }
    let mut value: serde_json::Value = serde_json::from_str(json).ok()?;
    strip(&mut value);
    serde_json::to_string(&value).ok()
}

#[test]
fn every_fixture_matches_the_library_render() {
    let root = fixtures();
    let state = state();
    let mut files = Vec::new();
    all_files(&root, &mut files);
    files.sort();
    assert!(!files.is_empty(), "no fixtures found");

    let mut comparisons = 0usize;
    let mut equal = 0usize;
    let mut equal_pdf_geometry = 0usize;
    let mut refused_both = 0usize;
    let mut capped: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    for path in &files {
        let relative = path.strip_prefix(&root).unwrap().display().to_string();
        let is_pdf = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("pdf"))
            .unwrap_or(false);
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                failures.push(format!("{relative}: unreadable: {error}"));
                continue;
            }
        };
        for output in Output::ALL {
            comparisons += 1;
            let expected = library_render(path, &bytes, output);
            let actual = service_render(&state, path, &bytes, output);
            let verdict = match (&expected, &actual) {
                (Ok(want), Ok(got)) if want == got => {
                    equal += 1;
                    "equal".to_string()
                }
                (Err(_), Err(error))
                    if error.code == "body_too_large" || error.code == "page_limit_exceeded" =>
                {
                    capped.push(format!(
                        "{relative} [{}] {}: {}",
                        output.as_str(),
                        error.code,
                        error.message
                    ));
                    format!("capped:{}", error.code)
                }
                (Err(_), Err(error)) => {
                    refused_both += 1;
                    format!("refused-both:{}", error.code)
                }
                (Ok(want), Ok(got))
                    if output == Output::DoclingJson
                        && is_pdf
                        && without_bbox(want).is_some()
                        && without_bbox(want) == without_bbox(got) =>
                {
                    equal_pdf_geometry += 1;
                    "equal-except-pdf-bbox".to_string()
                }
                (Ok(want), Ok(got)) => {
                    let failure = format!(
                        "{relative} [{}]: service body differs from the library render ({} vs {} bytes)",
                        output.as_str(),
                        got.len(),
                        want.len()
                    );
                    failures.push(failure);
                    "MISMATCH".to_string()
                }
                (Ok(_), Err(error)) => {
                    let failure = format!(
                        "{relative} [{}]: library rendered but the service refused: {} ({})",
                        output.as_str(),
                        error.code,
                        error.message
                    );
                    failures.push(failure);
                    "MISMATCH".to_string()
                }
                (Err(error), Ok(_)) => {
                    let failure = format!(
                        "{relative} [{}]: library refused ({error}) but the service rendered",
                        output.as_str()
                    );
                    failures.push(failure);
                    "MISMATCH".to_string()
                }
            };
            println!(
                "CONTRACT fixture={relative} format={} verdict={verdict}",
                output.as_str()
            );
        }
    }

    println!(
        "CONTRACT SUMMARY fixtures={} comparisons={comparisons} equal={equal} equal_except_pdf_bbox={equal_pdf_geometry} refused_both={refused_both} capped={} failures={}",
        files.len(),
        capped.len(),
        failures.len()
    );
    for line in &capped {
        println!("CONTRACT CAPPED {line}");
    }
    assert!(
        failures.is_empty(),
        "{} contract failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert_eq!(comparisons, files.len() * Output::ALL.len());
}

#[test]
fn scanned_pdf_upload_ocr_uses_the_supplied_bytes_not_the_filename() {
    if std::process::Command::new("tesseract")
        .arg("--version")
        .output()
        .is_err()
    {
        return;
    }
    let bytes = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("benches/ocr/fixtures/scanned-text.pdf"),
    )
    .unwrap();
    let result = convert_document(
        &state(),
        DocumentInput {
            bytes,
            filename: "nonexistent-merchant-menu.pdf".into(),
            source_kind: "upload",
        },
        &ConvertOptionsSpec {
            ocr: Some(true),
            ocr_max_pages: Some(2),
            ocr_timeout_secs: Some(30),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(result.body.contains("<!-- page 1 -->"), "{}", result.body);
    assert!(
        result
            .body
            .lines()
            .skip(1)
            .any(|line| line.chars().any(char::is_alphabetic)),
        "{}",
        result.body
    );
}

#[test]
fn raster_ocr_rejects_invalid_or_overlarge_data_before_process_start() {
    let opts = superdocuments::pdf::OcrOptions::default();
    assert!(superdocuments::pdf::ocr_image_bytes(b"not an image", &opts).is_err());
    let mut oversized = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    oversized.extend(100_000u32.to_be_bytes());
    oversized.extend(100_000u32.to_be_bytes());
    assert!(superdocuments::pdf::ocr_image_bytes(&oversized, &opts).is_err());
}
