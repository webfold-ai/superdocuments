//! Per-fixture conversion latency: superdocuments against anydoc, in process and as a fresh process.
//!
//! Hot: the same bytes are converted `iterations` times back to back and the output is consumed by
//! `black_box`; `samples` such sample means are taken after `warmup` calls, and their median is
//! reported per fixture. Cold: this binary is launched fresh (`one <tool> <path>`), reads the file
//! and converts it once; the OS page cache is warm. The two tools visit each fixture in alternating
//! order so a thermal or allocator drift cannot favour one of them.
//!
//! Quality is conversion success and output size only; there is no independent gold score.
//!
//! ```text
//! documents --fixtures <anydoc>/tests/fixtures --out documents.json [--manifest fixtures-sha256.txt]
//!            [--warmup 2] [--samples 7] [--iterations 20]
//! ```
//!
//! Fixtures: every file whose extension equals its directory name under `--fixtures`, in the
//! `docx`, `pptx`, `xlsx`, `xls`, `xlsb`, `ods`, `odt`, `epub`, `rtf` and `csv` directories.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const FORMATS: [&str; 10] = [
    "docx", "pptx", "xlsx", "xls", "xlsb", "ods", "odt", "epub", "rtf", "csv",
];
const TOOLS: [&str; 2] = ["superdocuments", "anydoc"];

fn convert(tool: &str, extension: &str, bytes: &[u8]) -> Result<String, String> {
    match tool {
        "superdocuments" => superdocuments::document::convert_bytes(extension, black_box(bytes)),
        "anydoc" => {
            let format =
                anydoc::Format::from_extension(extension).ok_or("anydoc unsupported extension")?;
            anydoc::to_markdown_bytes(black_box(bytes), format).map_err(|e| e.to_string())
        }
        _ => Err(format!("unknown tool: {tool}")),
    }
}

fn fixtures(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    for format in FORMATS {
        let dir = root.join(format);
        if !dir.exists() {
            continue;
        }
        for item in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let path = item.map_err(|e| e.to_string())?.path();
            if path.extension().and_then(|e| e.to_str()) == Some(format) {
                paths.push(path);
            }
        }
    }
    paths.sort();
    Ok(paths)
}

fn median(values: &[f64]) -> f64 {
    let mut values = values.to_vec();
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn hot(
    tool: &str,
    extension: &str,
    bytes: &[u8],
    warmup: usize,
    samples: usize,
    iterations: usize,
) -> Result<Vec<f64>, String> {
    for _ in 0..warmup {
        black_box(convert(tool, extension, bytes)?);
    }
    let mut values = Vec::new();
    for _ in 0..samples {
        let start = Instant::now();
        for _ in 0..iterations {
            black_box(convert(tool, extension, bytes)?);
        }
        values.push(start.elapsed().as_secs_f64() * 1e6 / iterations as f64);
    }
    Ok(values)
}

fn cold(exe: &Path, tool: &str, path: &Path, warmup: usize, samples: usize) -> Result<Vec<f64>, String> {
    let mut values = Vec::new();
    for index in 0..warmup + samples {
        let start = Instant::now();
        let child = Command::new(exe)
            .arg("one")
            .arg(tool)
            .arg(path)
            .output()
            .map_err(|e| e.to_string())?;
        let elapsed = start.elapsed().as_secs_f64() * 1e3;
        if !child.status.success() {
            return Err(String::from_utf8_lossy(&child.stderr).into_owned());
        }
        if index >= warmup {
            values.push(elapsed);
        }
    }
    Ok(values)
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

fn one(args: &[String]) -> Result<(), String> {
    let tool = args.get(2).ok_or("missing tool")?;
    let path = Path::new(args.get(3).ok_or("missing path")?);
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .ok_or("missing extension")?;
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    println!("{}", black_box(convert(tool, extension, &bytes)?).len());
    Ok(())
}

fn run(args: &[String]) -> Result<(), String> {
    let root = PathBuf::from(arg(args, "--fixtures", ""));
    let output = PathBuf::from(arg(args, "--out", "documents.json"));
    let manifest = arg(args, "--manifest", "");
    let warmup = number(args, "--warmup", 2)?;
    let samples = number(args, "--samples", 7)?;
    let iterations = number(args, "--iterations", 20)?;
    if samples == 0 || iterations == 0 {
        return Err("samples and iterations must be positive".into());
    }
    let paths = fixtures(&root)?;
    if paths.is_empty() {
        return Err("no supported fixtures found".into());
    }
    if !manifest.is_empty() {
        write_manifest(&paths, &root, Path::new(&manifest))?;
    }
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let mut rows = Vec::<Value>::new();
    for (index, path) in paths.iter().enumerate() {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let order = if index % 2 == 0 {
            ["superdocuments", "anydoc"]
        } else {
            ["anydoc", "superdocuments"]
        };
        for tool in order {
            let fixture = path.strip_prefix(&root).unwrap_or(path).display().to_string();
            let row = match convert(tool, extension, &bytes) {
                Ok(markdown) => {
                    match (
                        hot(tool, extension, &bytes, warmup, samples, iterations),
                        cold(&exe, tool, path, warmup, samples),
                    ) {
                        (Ok(hot), Ok(cold)) => json!({
                            "fixture": fixture, "tool": tool, "input_bytes": bytes.len(),
                            "output_bytes": markdown.len(), "status": "ok",
                            "hot_median_us": median(&hot), "cold_median_ms": median(&cold),
                            "hot_us": hot, "cold_ms": cold,
                        }),
                        (hot, cold) => json!({
                            "fixture": fixture, "tool": tool, "status": "error",
                            "error": format!("hot={hot:?}; cold={cold:?}"),
                        }),
                    }
                }
                Err(error) => json!({
                    "fixture": fixture, "tool": tool, "status": "error", "error": error,
                }),
            };
            rows.push(row);
        }
    }
    let mut summary = serde_json::Map::new();
    let ok: HashSet<(String, String)> = rows
        .iter()
        .filter(|row| row["status"] == "ok")
        .filter_map(|row| {
            Some((
                row["tool"].as_str()?.to_string(),
                row["fixture"].as_str()?.to_string(),
            ))
        })
        .collect();
    let matched: HashSet<String> = TOOLS
        .iter()
        .map(|tool| tool.to_string())
        .map(|tool| {
            ok.iter()
                .filter(|(t, _)| *t == tool)
                .map(|(_, f)| f.clone())
                .collect::<HashSet<_>>()
        })
        .reduce(|a, b| a.intersection(&b).cloned().collect())
        .unwrap_or_default();
    for tool in TOOLS {
        let selected: Vec<&Value> = rows
            .iter()
            .filter(|row| row["tool"] == tool && row["fixture"].as_str().is_some_and(|f| matched.contains(f)))
            .collect();
        let hot: Vec<f64> = selected.iter().filter_map(|row| row["hot_median_us"].as_f64()).collect();
        let cold: Vec<f64> = selected.iter().filter_map(|row| row["cold_median_ms"].as_f64()).collect();
        let successes = rows.iter().filter(|row| row["tool"] == tool && row["status"] == "ok").count();
        let hot_median = if hot.is_empty() { f64::NAN } else { median(&hot) };
        let cold_median = if cold.is_empty() { f64::NAN } else { median(&cold) };
        println!(
            "{tool}: {successes}/{} converted; {} fixtures converted by both; hot median {hot_median:.1} us, cold median {cold_median:.2} ms",
            paths.len(),
            selected.len(),
        );
        summary.insert(
            tool.to_string(),
            json!({
                "converted": successes,
                "matched_fixtures": selected.len(),
                "hot_median_us": hot_median,
                "cold_median_ms": cold_median,
            }),
        );
    }
    let ratio = |key: &str| -> f64 {
        let ours = summary["superdocuments"][key].as_f64().unwrap_or(f64::NAN);
        let theirs = summary["anydoc"][key].as_f64().unwrap_or(f64::NAN);
        theirs / ours
    };
    let anydoc_over_superdocuments = json!({
        "hot": ratio("hot_median_us"),
        "cold": ratio("cold_median_ms"),
    });
    println!(
        "hot: anydoc / superdocuments = {:.2}x; cold: anydoc / superdocuments = {:.2}x (median over the {} matched fixtures)",
        anydoc_over_superdocuments["hot"].as_f64().unwrap_or(f64::NAN),
        anydoc_over_superdocuments["cold"].as_f64().unwrap_or(f64::NAN),
        matched.len(),
    );
    let report = json!({
        "schema": 1,
        "bench": "documents",
        "fixtures": paths.len(),
        "warmup": warmup,
        "samples": samples,
        "hot_iterations": iterations,
        "hot_contract": "same bytes, direct Rust conversion, output consumed by black_box; median of sample means",
        "cold_contract": "the runner binary launched fresh, reads the file and converts once; OS page cache warm",
        "quality_contract": "conversion success and output size only; no independent gold quality score",
        "summary": summary,
        "anydoc_over_superdocuments": anydoc_over_superdocuments,
        "rows": rows,
    });
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&output, serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    println!("{}", output.display());
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let result = if args.get(1).is_some_and(|mode| mode == "one") {
        one(&args)
    } else {
        run(&args)
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
