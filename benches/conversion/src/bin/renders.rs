//! Per-fixture render latency: the model-free renders of the typed document beside Markdown,
//! on the same fixtures, through the same hot-latency contract as `documents`.
//!
//! Each fixture is converted to Markdown (the baseline column) and once to a DoclingDocument;
//! every render then runs on that same typed document `iterations` times per sample, the sample
//! mean is taken, and the median of `samples` means is reported. The typed build is timed too,
//! but it is not part of a render's column.
//!
//! ```text
//! renders --fixtures tests/fixtures --out renders.json [--manifest fixtures-sha256.txt]
//!         [--warmup 1] [--samples 5] [--iterations 5]
//! ```
//!
//! Fixtures: every readable document under `--fixtures` whose extension is in [`EXTENSIONS`],
//! skipping expected-output text files (`*.expected.txt`, `*.golden.*`).

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

const EXTENSIONS: [&str; 25] = [
    "docx", "docm", "doc", "pptx", "xlsx", "xlsm", "xls", "xlsb", "ods", "odt", "odp", "epub",
    "rtf", "csv", "html", "htm", "xhtml", "tex", "latex", "bib", "vtt", "ics", "eml", "md", "pdf",
];

const COLUMNS: [&str; 8] = [
    "markdown",
    "typed",
    "yaml",
    "html_split_page",
    "text",
    "vtt",
    "latex",
    "chunks",
];

/// The Markdown baseline: the document converter, or the PDF text extractor (PDFs are
/// not routed through `document::convert_bytes`).
fn markdown_of(extension: &str, bytes: &[u8]) -> Result<String, String> {
    if extension == "pdf" {
        superdocuments::pdf::extract_markdown(bytes).map_err(|e| e.to_string())
    } else {
        superdocuments::document::convert_bytes(extension, bytes)
    }
}

fn fixtures(root: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.contains(".expected.") || name.contains(".golden.") {
                continue;
            }
            let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()) {
                paths.push(path);
            }
        }
    }
    paths.sort();
    paths
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut values = values.to_vec();
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn timed<T>(
    mut f: impl FnMut() -> T,
    warmup: usize,
    samples: usize,
    iterations: usize,
) -> Vec<f64> {
    for _ in 0..warmup {
        black_box(f());
    }
    let mut values = Vec::new();
    for _ in 0..samples {
        let start = Instant::now();
        for _ in 0..iterations {
            black_box(f());
        }
        values.push(start.elapsed().as_secs_f64() * 1e6 / iterations as f64);
    }
    values
}

fn arg(args: &[String], key: &str, default: &str) -> String {
    args.windows(2)
        .find(|pair| pair[0] == key)
        .map_or(default.to_string(), |pair| pair[1].clone())
}

fn number(args: &[String], key: &str, default: usize) -> Result<usize, String> {
    arg(args, key, &default.to_string())
        .parse()
        .map_err(|e: std::num::ParseIntError| format!("{key}: {e}"))
}

fn write_manifest(paths: &[PathBuf], root: &Path, path: &Path) -> Result<(), String> {
    let mut lines = Vec::new();
    for file in paths {
        let bytes = fs::read(file).map_err(|e| e.to_string())?;
        let digest = Sha256::digest(&bytes);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        lines.push(format!(
            "{hex}  {}",
            file.strip_prefix(root).unwrap_or(file).display()
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, lines.join("\n") + "\n").map_err(|e| e.to_string())
}

fn run(args: &[String]) -> Result<(), String> {
    let root = PathBuf::from(arg(args, "--fixtures", ""));
    let output = PathBuf::from(arg(args, "--out", "renders.json"));
    let manifest = arg(args, "--manifest", "");
    let warmup = number(args, "--warmup", 1)?;
    let samples = number(args, "--samples", 5)?;
    let iterations = number(args, "--iterations", 5)?;
    if !root.is_dir() {
        return Err(format!("--fixtures is not a directory: {}", root.display()));
    }
    if samples == 0 || iterations == 0 {
        return Err("samples and iterations must be positive".into());
    }
    let paths = fixtures(&root);
    if paths.is_empty() {
        return Err("no supported fixtures found".into());
    }
    if !manifest.is_empty() {
        write_manifest(&paths, &root, Path::new(&manifest))?;
    }

    let mut rows = Vec::<Value>::new();
    let mut approx_tokens = 0usize;
    let mut words = 0usize;
    let mut chars = 0usize;
    for path in &paths {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("document");
        let fixture = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .display()
            .to_string();

        let Ok(markdown) = markdown_of(&extension, &bytes) else {
            rows.push(json!({"fixture": fixture, "status": "skipped", "reason": "Markdown conversion failed"}));
            continue;
        };
        let markdown_us = median(&timed(
            || markdown_of(&extension, &bytes).unwrap(),
            warmup,
            samples,
            iterations,
        ));
        let Ok(typed) = superdocuments::docling::convert_bytes(&extension, &bytes, filename) else {
            rows.push(json!({"fixture": fixture, "status": "skipped", "reason": "DoclingDocument conversion failed"}));
            continue;
        };
        let typed_us = median(&timed(
            || superdocuments::docling::convert_bytes(&extension, &bytes, filename).unwrap(),
            warmup,
            samples,
            iterations,
        ));
        let yaml_us = median(&timed(
            || typed.export_to_yaml(),
            warmup,
            samples,
            iterations,
        ));
        let html_us = median(&timed(
            || typed.export_to_html_split_page(),
            warmup,
            samples,
            iterations,
        ));
        let text_us = median(&timed(
            || typed.export_to_text(),
            warmup,
            samples,
            iterations,
        ));
        let vtt_us = median(&timed(
            || typed.export_to_vtt(),
            warmup,
            samples,
            iterations,
        ));
        let latex_us = median(&timed(
            || typed.export_to_latex(),
            warmup,
            samples,
            iterations,
        ));
        let chunks_us = median(&timed(
            || {
                superdocuments::docling::chunk(
                    &typed,
                    &superdocuments::docling::ChunkOptions::default(),
                )
            },
            warmup,
            samples,
            iterations,
        ));
        let content = superdocuments::docling::text_content(&typed);
        let approx = superdocuments::docling::count_tokens(&content);
        let fixture_words = content.split_whitespace().count();
        let fixture_chars = content.chars().count();
        approx_tokens += approx;
        words += fixture_words;
        chars += fixture_chars;
        println!(
            "{fixture}: markdown {markdown_us:.1} us; yaml {yaml_us:.1}; html_split_page {html_us:.1}; text {text_us:.1}; vtt {vtt_us:.1}; latex {latex_us:.1}; chunks {chunks_us:.1}; typed {typed_us:.1}; tokens {approx} vs words {fixture_words} vs chars {fixture_chars}"
        );
        rows.push(json!({
            "fixture": fixture,
            "extension": extension,
            "input_bytes": bytes.len(),
            "markdown_output_bytes": markdown.len(),
            "status": "ok",
            "markdown_us": markdown_us,
            "typed_us": typed_us,
            "yaml_us": yaml_us,
            "html_split_page_us": html_us,
            "text_us": text_us,
            "vtt_us": vtt_us,
            "latex_us": latex_us,
            "chunks_us": chunks_us,
            "tokens": {"approx": approx, "words": fixture_words, "chars": fixture_chars},
        }));
    }

    let ok: Vec<&Value> = rows.iter().filter(|row| row["status"] == "ok").collect();
    let mut summary = serde_json::Map::new();
    for column in COLUMNS {
        let key = format!("{column}_us");
        let values: Vec<f64> = ok.iter().filter_map(|row| row[&key].as_f64()).collect();
        summary.insert(key, json!(median(&values)));
    }
    summary.insert("fixtures_measured".into(), json!(ok.len()));
    summary.insert("fixtures_total".into(), json!(paths.len()));
    let markdown = summary["markdown_us"].as_f64().unwrap_or(f64::NAN);
    let mut against_markdown = serde_json::Map::new();
    for column in COLUMNS {
        let other = summary[&format!("{column}_us")]
            .as_f64()
            .unwrap_or(f64::NAN);
        against_markdown.insert(column.to_string(), json!(other / markdown));
    }
    let chars_per_token = if approx_tokens == 0 {
        f64::NAN
    } else {
        chars as f64 / approx_tokens as f64
    };
    println!(
        "{} of {} fixtures measured; median markdown {:.1} us; yaml {:.1}; html_split_page {:.1}; text {:.1}; vtt {:.1}; latex {:.1}; chunks {:.1}; typed {:.1}",
        ok.len(),
        paths.len(),
        summary["markdown_us"].as_f64().unwrap_or(f64::NAN),
        summary["yaml_us"].as_f64().unwrap_or(f64::NAN),
        summary["html_split_page_us"].as_f64().unwrap_or(f64::NAN),
        summary["text_us"].as_f64().unwrap_or(f64::NAN),
        summary["vtt_us"].as_f64().unwrap_or(f64::NAN),
        summary["latex_us"].as_f64().unwrap_or(f64::NAN),
        summary["chunks_us"].as_f64().unwrap_or(f64::NAN),
        summary["typed_us"].as_f64().unwrap_or(f64::NAN),
    );
    println!(
        "token approximation over the measured corpus: {approx_tokens} tokens, {words} whitespace words, {chars} chars ({chars_per_token:.2} chars/token)"
    );
    let report = json!({
        "schema": 1,
        "bench": "renders",
        "fixtures": paths.len(),
        "warmup": warmup,
        "samples": samples,
        "iterations": iterations,
        "contract": "hot render latency on one typed document per fixture, output consumed by black_box; median of sample means; Markdown is convert_bytes on the same bytes",
        "tokenizer": {
            "name": superdocuments::docling::TOKENIZER_NAME,
            "approximation": true,
            "corpus_tokens": approx_tokens,
            "corpus_whitespace_words": words,
            "corpus_chars": chars,
            "chars_per_token": chars_per_token,
            "words_per_token": if approx_tokens == 0 { f64::NAN } else { words as f64 / approx_tokens as f64 },
        },
        "summary": summary,
        "render_over_markdown": against_markdown,
        "rows": rows,
    });
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(
        &output,
        serde_json::to_string_pretty(&report).unwrap() + "\n",
    )
    .map_err(|e| e.to_string())?;
    println!("wrote {}", output.display());
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if let Err(error) = run(&args) {
        eprintln!("renders: {error}");
        std::process::exit(1);
    }
}
