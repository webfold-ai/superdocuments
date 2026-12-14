//! PDF to text, side by side with poppler's `pdftotext` and with Tesseract run directly: character
//! error rate (CER) against each fixture's `.expected.txt`, and median wall time per call.
//!
//! Tools:
//!   `superdocuments_native`  in-process native text extraction only (`pdf::extract_file`).
//!   `superdocuments`         the shipped route: native text first, Tesseract OCR for the pages that
//!                            have none (`pdf::extract_file_with_ocr_options`, default options).
//!   `pdftotext`              subprocess: `pdftotext -layout -nopgbrk <pdf> -` (poppler-utils).
//!   `tesseract_direct`       subprocess: `pdftoppm -r 200 -png <pdf> <prefix>`, then
//!                            `tesseract <page> <out> --psm 3` per page.
//!
//! CER is the alphanumeric-lowercase Levenshtein distance over the reference length. Row 0 of the
//! distance table is `0..=m`, so extra leading text in the hypothesis is charged. `<!-- page N -->`
//! lines are dropped before normalising, as the crate's own test helper does. CER is `null` when
//! either side is empty. Timing: `iterations` back-to-back calls per sample, `samples` samples
//! after `warmup` calls; the median per-call wall time is reported.
//!
//! ```text
//! pdf_text --fixtures tests/fixtures --out pdf-text.json [--manifest pdf-text-fixtures-sha256.txt]
//!          [--warmup 1] [--samples 5] [--iterations 2]
//! ```

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use superdocuments::pdf::{
    extract_file, extract_file_with_ocr_options, OcrConfig, OcrMetrics, OcrOptions,
};

#[derive(Clone, Debug)]
struct Fixture {
    path: PathBuf,
    bytes_len: u64,
    /// Alphanumeric-lowercase ground truth from `<fixture>.expected.txt`, when present.
    ground_truth: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Native,
    Shipped,
    Pdftotext,
    TesseractDirect,
}

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::Native => "superdocuments_native",
            Self::Shipped => "superdocuments",
            Self::Pdftotext => "pdftotext",
            Self::TesseractDirect => "tesseract_direct",
        }
    }

    fn all() -> [Self; 4] {
        [Self::Native, Self::Shipped, Self::Pdftotext, Self::TesseractDirect]
    }

    /// Column order of the Markdown table: the shipped route first.
    const TABLE_ORDER: [Self; 4] = [Self::Shipped, Self::Native, Self::Pdftotext, Self::TesseractDirect];

    fn subprocess(self) -> Option<&'static str> {
        match self {
            Self::Pdftotext => Some("pdftotext"),
            Self::TesseractDirect => Some("pdftoppm"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Cell {
    wall_secs: f64,
    error_count: u64,
    output_text: String,
    native_hits: u64,
    ocr_attempts: u64,
    rendered_pages: u64,
    recognize_secs: f64,
}

fn load_fixtures(root: &Path) -> Result<Vec<Fixture>, String> {
    let mut out = Vec::new();
    for item in fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))? {
        let path = item.map_err(|e| e.to_string())?.path();
        if !path.is_file() {
            continue;
        }
        if path
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            != Some("pdf".to_string())
        {
            continue;
        }
        let bytes_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let gt_path = path.with_extension("expected.txt");
        let ground_truth = fs::read_to_string(&gt_path).ok().map(|s| normalize(&s));
        out.push(Fixture {
            path,
            bytes_len,
            ground_truth,
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// Alphanumeric-lowercase collapse, as the crate's PDF tests normalise.
fn normalize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
        }
    }
    out
}

/// Drop `<!-- page N -->` marker lines, then normalise.
fn normalize_ocr_markdown(md: &str) -> String {
    let mut joined = String::with_capacity(md.len());
    for line in md.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("<!-- page ") || trimmed.is_empty() {
            continue;
        }
        if !joined.is_empty() {
            joined.push('\n');
        }
        joined.push_str(trimmed);
    }
    normalize(&joined)
}

/// Character error rate: Levenshtein distance over the reference length, or `None` when either
/// side is empty.
fn cer(reference: &str, hypothesis: &str) -> Option<f64> {
    if reference.is_empty() || hypothesis.is_empty() {
        return None;
    }
    let ref_chars: Vec<char> = reference.chars().collect();
    let hyp_chars: Vec<char> = hypothesis.chars().collect();
    let n = ref_chars.len();
    let m = hyp_chars.len();
    // Row 0 is 0..=m: a hypothesis prefix is charged, never free.
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut curr = vec![0usize; m + 1];
    for i in 1..=n {
        curr[0] = i;
        for j in 1..=m {
            let cost = usize::from(ref_chars[i - 1] != hyp_chars[j - 1]);
            curr[j] = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    Some(prev[m] as f64 / n as f64)
}

fn run_native(fixture: &Fixture, iterations: u64) -> Result<Cell, String> {
    let mut cell = Cell::default();
    let start = Instant::now();
    for _ in 0..iterations {
        match extract_file(&fixture.path) {
            Ok(text) => cell.output_text = text,
            Err(e) => {
                cell.error_count += 1;
                eprintln!("  native error on {}: {e}", fixture.path.display());
            }
        }
    }
    cell.wall_secs = start.elapsed().as_secs_f64();
    Ok(cell)
}

fn run_shipped(fixture: &Fixture, iterations: u64) -> Result<Cell, String> {
    let metrics = OcrMetrics::new();
    let options = OcrOptions {
        config: OcrConfig {
            metrics: Some(metrics.clone()),
            log_path: None,
        },
        ..Default::default()
    };
    let before = metrics.snapshot();
    let mut cell = Cell::default();
    let start = Instant::now();
    for _ in 0..iterations {
        match extract_file_with_ocr_options(&fixture.path, &options) {
            Ok(text) => cell.output_text = black_box(text),
            Err(e) => {
                cell.error_count += 1;
                eprintln!("  shipped-route error on {}: {e}", fixture.path.display());
            }
        }
    }
    cell.wall_secs = start.elapsed().as_secs_f64();
    let delta = metrics.snapshot().delta(&before);
    cell.native_hits = delta.native_hits_total;
    cell.ocr_attempts = delta.ocr_attempts_total;
    cell.rendered_pages = delta.rendered_pages_total;
    cell.recognize_secs = delta.recognize_seconds_sum;
    Ok(cell)
}

fn run_tesseract_direct(fixture: &Fixture, iterations: u64) -> Result<Cell, String> {
    let mut cell = Cell::default();
    let start = Instant::now();
    let tmp = env::temp_dir().join(format!(
        "pdf-text-bench-{}-{}",
        std::process::id(),
        fixture.path.file_stem().and_then(|s| s.to_str()).unwrap_or("pdf")
    ));
    for _ in 0..iterations {
        let _ = fs::create_dir_all(&tmp);
        let prefix = tmp.join("page");
        let render = Command::new("pdftoppm")
            .args([
                "-r",
                "200",
                "-png",
                fixture.path.to_str().unwrap_or(""),
                prefix.to_str().unwrap_or(""),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if render.is_err() {
            cell.error_count += 1;
            continue;
        }
        let mut combined = String::new();
        let mut pages = Vec::new();
        if let Ok(read) = fs::read_dir(&tmp) {
            for entry in read.flatten() {
                let p = entry.path();
                if p.extension().and_then(|s| s.to_str()) == Some("png") {
                    pages.push(p);
                }
            }
        }
        pages.sort();
        for page in pages {
            let txt = page.with_extension("txt");
            let ocr = Command::new("tesseract")
                .arg(&page)
                .arg(txt.with_extension(""))
                .args(["--psm", "3"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if ocr.is_err() {
                cell.error_count += 1;
                continue;
            }
            if let Ok(s) = fs::read_to_string(&txt) {
                combined.push_str(&s);
                combined.push('\n');
            }
            let _ = fs::remove_file(&page);
            let _ = fs::remove_file(&txt);
        }
        cell.output_text = combined;
    }
    let _ = fs::remove_dir_all(&tmp);
    cell.wall_secs = start.elapsed().as_secs_f64();
    Ok(cell)
}

fn run_pdftotext(fixture: &Fixture, iterations: u64) -> Result<Cell, String> {
    let mut cell = Cell::default();
    let start = Instant::now();
    for _ in 0..iterations {
        let output = Command::new("pdftotext")
            .args(["-layout", "-nopgbrk"])
            .arg(&fixture.path)
            .arg("-")
            .output();
        match output {
            Ok(o) if o.status.success() => cell.output_text = String::from_utf8_lossy(&o.stdout).into_owned(),
            Ok(o) => {
                cell.error_count += 1;
                eprintln!(
                    "  pdftotext error on {}: {}",
                    fixture.path.display(),
                    String::from_utf8_lossy(&o.stderr).trim()
                );
            }
            Err(e) => {
                cell.error_count += 1;
                eprintln!("  pdftotext spawn error on {}: {e}", fixture.path.display());
            }
        }
    }
    cell.wall_secs = start.elapsed().as_secs_f64();
    Ok(cell)
}

fn command_available(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn run_tool(tool: Tool, fixture: &Fixture, iterations: u64) -> Result<Cell, String> {
    match tool {
        Tool::Native => run_native(fixture, iterations),
        Tool::Shipped => run_shipped(fixture, iterations),
        Tool::Pdftotext => run_pdftotext(fixture, iterations),
        Tool::TesseractDirect => run_tesseract_direct(fixture, iterations),
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n == 0 {
        f64::NAN
    } else {
        values[n / 2]
    }
}

fn arg(args: &[String], key: &str, default: &str) -> String {
    args.windows(2)
        .find(|pair| pair[0] == key)
        .map_or(default.to_string(), |pair| pair[1].clone())
}

fn number(args: &[String], key: &str, default: u64) -> Result<u64, String> {
    arg(args, key, &default.to_string())
        .parse()
        .map_err(|e: std::num::ParseIntError| format!("{key}: {e}"))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let digest = Sha256::digest(&bytes);
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn write_manifest(fixtures: &[Fixture], root: &Path, path: &Path) -> Result<(), String> {
    let mut lines = Vec::new();
    for fixture in fixtures {
        let rel = fixture.path.strip_prefix(root).unwrap_or(&fixture.path);
        lines.push(format!("{}  {}", sha256_file(&fixture.path)?, rel.display()));
        let gt = fixture.path.with_extension("expected.txt");
        if gt.exists() {
            lines.push(format!("{}  {}", sha256_file(&gt)?, gt.strip_prefix(root).unwrap_or(&gt).display()));
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, lines.join("\n") + "\n").map_err(|e| e.to_string())
}

fn fmt_ms(ms: f64) -> String {
    if ms >= 100.0 {
        format!("{ms:.0}")
    } else {
        format!("{ms:.1}")
    }
}

fn fmt_cer(cer: Option<f64>) -> String {
    match cer {
        Some(v) => format!("{v:.3}"),
        None => "—".to_string(),
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().collect();
    let fixtures_dir = PathBuf::from(arg(&args, "--fixtures", "tests/fixtures"));
    let out = PathBuf::from(arg(&args, "--out", "pdf-text.json"));
    let manifest = arg(&args, "--manifest", "");
    let warmup = number(&args, "--warmup", 1)?;
    let samples = number(&args, "--samples", 5)?;
    let iterations = number(&args, "--iterations", 2)?;
    if samples == 0 || iterations == 0 {
        return Err("samples and iterations must be positive".into());
    }
    let fixtures = load_fixtures(&fixtures_dir)?;
    if fixtures.is_empty() {
        return Err(format!("no PDFs found under {}", fixtures_dir.display()));
    }
    if !manifest.is_empty() {
        write_manifest(&fixtures, &fixtures_dir, Path::new(&manifest))?;
    }
    for tool in Tool::all() {
        if let Some(command) = tool.subprocess() {
            if !command_available(command) {
                return Err(format!("{} is not on PATH; install poppler-utils", command));
            }
        }
    }
    if !command_available("tesseract") {
        return Err("tesseract is not on PATH; the shipped route and tesseract_direct need it".into());
    }
    eprintln!(
        "loaded {} fixtures from {}; warmup {warmup}, samples {samples}, iterations {iterations}",
        fixtures.len(),
        fixtures_dir.display()
    );

    let mut rows = Vec::<Value>::new();
    for tool in Tool::all() {
        for fixture in &fixtures {
            for _ in 0..warmup {
                black_box(run_tool(tool, fixture, 1)?);
            }
            let mut per_sample_ms = Vec::with_capacity(samples as usize);
            let mut last = Cell::default();
            let mut errors = 0u64;
            for _ in 0..samples {
                let cell = run_tool(tool, fixture, iterations)?;
                per_sample_ms.push(cell.wall_secs * 1e3 / iterations as f64);
                errors += cell.error_count;
                last = cell;
            }
            let hyp = normalize_ocr_markdown(&last.output_text);
            let score = fixture.ground_truth.as_ref().and_then(|gt| cer(gt, &hyp));
            let median_ms = median(&mut per_sample_ms);
            let name = fixture.path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            eprintln!(
                "  {:22} {:28} {:>9} ms  CER {}  output {} chars, errors {errors}",
                tool.name(),
                name,
                fmt_ms(median_ms),
                fmt_cer(score),
                hyp.len()
            );
            rows.push(json!({
                "tool": tool.name(),
                "fixture": name,
                "input_bytes": fixture.bytes_len,
                "median_ms": median_ms,
                "samples_ms": per_sample_ms,
                "cer": score,
                "output_alnum_chars": hyp.len(),
                "has_ground_truth": fixture.ground_truth.is_some(),
                "error_count": errors,
                "native_hits": last.native_hits,
                "ocr_attempts": last.ocr_attempts,
                "rendered_pages": last.rendered_pages,
                "recognize_secs_total": last.recognize_secs,
            }));
        }
    }

    let mut table = String::new();
    table.push_str("| Fixture | superdocuments (shipped route) | native only | pdftotext | tesseract direct |\n");
    table.push_str("|---|---|---|---|---|\n");
    for fixture in &fixtures {
        let name = fixture.path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let mut cells = Vec::new();
        for tool in Tool::TABLE_ORDER {
            let row = rows
                .iter()
                .find(|r| r["tool"] == tool.name() && r["fixture"] == name)
                .ok_or("missing row")?;
            let empty = row["output_alnum_chars"].as_u64() == Some(0);
            let text = if empty {
                "empty".to_string()
            } else {
                format!(
                    "{} ms, {}",
                    fmt_ms(row["median_ms"].as_f64().unwrap_or(f64::NAN)),
                    fmt_cer(row["cer"].as_f64())
                )
            };
            cells.push(text);
        }
        table.push_str(&format!("| {name} | {} |\n", cells.join(" | ")));
    }
    println!("{}", table.trim_end());
    for tool in Tool::all() {
        let tool_rows: Vec<&Value> = rows.iter().filter(|r| r["tool"] == tool.name()).collect();
        let recovered = tool_rows.iter().filter(|r| r["output_alnum_chars"].as_u64().unwrap_or(0) > 0).count();
        let mut ms: Vec<f64> = tool_rows.iter().filter_map(|r| r["median_ms"].as_f64()).collect();
        let cers: Vec<f64> = tool_rows
            .iter()
            .filter(|r| r["output_alnum_chars"].as_u64().unwrap_or(0) > 0)
            .filter_map(|r| r["cer"].as_f64())
            .collect();
        let best = cers.iter().cloned().fold(f64::INFINITY, f64::min);
        let worst = cers.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        println!(
            "{}: recovered {recovered}/{} fixtures; median {} ms; CER {} to {} over {} scored fixtures",
            tool.name(),
            fixtures.len(),
            fmt_ms(median(&mut ms)),
            fmt_cer(if cers.is_empty() { None } else { Some(best) }),
            fmt_cer(if cers.is_empty() { None } else { Some(worst) }),
            cers.len(),
        );
    }

    let report = json!({
        "schema": 1,
        "bench": "pdf_text",
        "fixtures": fixtures.len(),
        "warmup": warmup,
        "samples": samples,
        "iterations": iterations,
        "timing_contract": "iterations back-to-back calls per sample; median per-call wall time over samples, after warmup calls; subprocess tools include process start-up",
        "cer_contract": "alphanumeric-lowercase Levenshtein distance over the reference length; page markers dropped; null when either side is empty",
        "pdftotext_flags": ["-layout", "-nopgbrk"],
        "tesseract_direct": "pdftoppm -r 200 -png, then tesseract --psm 3 per page",
        "shipped_route": "superdocuments::pdf::extract_file_with_ocr_options with default options (native text first, Tesseract for pages with none)",
        "table_markdown": table.trim_end(),
        "rows": rows,
    });
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&out, serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    fs::write(out.with_extension("md"), &table).map_err(|e| e.to_string())?;
    println!("{}", out.display());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
