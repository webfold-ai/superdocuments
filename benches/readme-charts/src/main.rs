//! Renders the benchmark PNGs on the benchmarks page (`docs/img/*.png`) from the rerun receipts.
//!
//! Every number a chart draws is read from the JSON reports committed under
//! `benches/rerun/<date>/` (`pdf-text.json`, `documents.json`, `throughput.json`), so a chart
//! cannot disagree with the receipt it comes from. The argument selects the rerun directory;
//! without one, the latest date under `benches/rerun/` is used. Regenerate with `cargo run`
//! from this directory (charton; not part of the superdocuments workspace).

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use charton::prelude::*;
use serde_json::Value;

/// The rerun directory the charts read: the argument, or the latest date under `benches/rerun/`.
fn rerun_dir() -> Result<PathBuf, Box<dyn Error>> {
    let root = Path::new("../../benches/rerun");
    if let Some(date) = std::env::args().nth(1) {
        return Ok(root.join(date));
    }
    let mut dates: Vec<PathBuf> = fs::read_dir(root)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect();
    dates.sort();
    dates
        .pop()
        .ok_or_else(|| -> Box<dyn Error> { "no rerun directory under benches/rerun/".into() })
}

fn load(dir: &Path, name: &str) -> Result<Value, Box<dyn Error>> {
    let text = fs::read_to_string(dir.join(name))
        .map_err(|e| format!("{}: {e}", dir.join(name).display()))?;
    Ok(serde_json::from_str(&text)?)
}

fn rows(report: &Value) -> Vec<&Value> {
    report["rows"]
        .as_array()
        .map(|rows| rows.iter().collect())
        .unwrap_or_default()
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or("")
}

fn number(row: &Value, key: &str) -> Option<f64> {
    row[key].as_f64()
}

/// CER by fixture and tool from `pdf-text.json`. Rows with no score (the tool produced no text)
/// are absent: a missing bar means no output. `superdocuments` is the shipped route.
fn chart_pdf_cer(report: &Value, date: &str, fixtures: u64) -> Result<(), Box<dyn Error>> {
    let mut fixture: Vec<&str> = Vec::new();
    let mut cer: Vec<f64> = Vec::new();
    let mut tool: Vec<&str> = Vec::new();
    for row in rows(report) {
        let label = match text(row, "tool") {
            "superdocuments" => "superdocuments",
            "pdftotext" => "pdftotext",
            "tesseract_direct" => "tesseract direct",
            _ => continue,
        };
        if let Some(value) = number(row, "cer") {
            fixture.push(text(row, "fixture"));
            cer.push(value);
            tool.push(label);
        }
    }
    let title = format!("PDF to text, accuracy by tool ({date}, {fixtures} fixtures)");
    chart!(fixture, cer, tool)?
        .mark_bar()?
        .encode((
            alt::x("fixture"),
            alt::y("cer").with_label("character error rate (lower is better)"),
            alt::color("tool"),
        ))?
        .configure_theme(|t| t.with_x_tick_label_angle(-40.0))
        .with_title(&title)
        .save("../../docs/img/bench-pdf-cer.png")?;
    Ok(())
}

/// Median wall time per call, milliseconds, log scale, from `pdf-text.json`: every tool.
fn chart_pdf_latency(report: &Value, date: &str, fixtures: u64) -> Result<(), Box<dyn Error>> {
    let mut fixture: Vec<&str> = Vec::new();
    let mut ms: Vec<f64> = Vec::new();
    let mut tool: Vec<&str> = Vec::new();
    for row in rows(report) {
        let label = match text(row, "tool") {
            "superdocuments" => "superdocuments",
            "superdocuments_native" => "native only",
            "pdftotext" => "pdftotext",
            "tesseract_direct" => "tesseract direct",
            _ => continue,
        };
        if let Some(value) = number(row, "median_ms") {
            fixture.push(text(row, "fixture"));
            ms.push(value);
            tool.push(label);
        }
    }
    let title = format!("PDF to text, latency by tool ({date}, {fixtures} fixtures)");
    chart!(fixture, ms, tool)?
        .mark_bar()?
        .encode((
            alt::x("fixture"),
            alt::y("ms").with_scale(Scale::Log).with_label("median per call, ms, log scale (lower is better)"),
            alt::color("tool"),
        ))?
        .configure_theme(|t| t.with_x_tick_label_angle(-40.0))
        .with_title(&title)
        .save("../../docs/img/bench-pdf-latency.png")?;
    Ok(())
}

/// Hot median per fixture in microseconds from `documents.json`: superdocuments against anydoc
/// over the fixtures both converted.
fn chart_hot_latency(report: &Value, date: &str) -> Result<(), Box<dyn Error>> {
    let fixtures = report["fixtures"].as_u64().unwrap_or(0);
    let corpus = format!("Documents, {fixtures} public fixtures");
    let summary = &report["summary"];
    let mut series: Vec<&str> = Vec::new();
    let mut microseconds: Vec<f64> = Vec::new();
    let mut tool: Vec<&str> = Vec::new();
    for (key, label) in [("superdocuments", "superdocuments"), ("anydoc", "anydoc")] {
        if let Some(value) = number(&summary[key], "hot_median_us") {
            series.push(corpus.as_str());
            microseconds.push(value);
            tool.push(label);
        }
    }
    let title = format!("In-process conversion, hot median per fixture ({date})");
    chart!(series, microseconds, tool)?
        .mark_bar()?
        .encode((
            alt::x("series"),
            alt::y("microseconds").with_label("hot median per fixture, µs (lower is better)"),
            alt::color("tool"),
        ))?
        .with_title(&title)
        .save("../../docs/img/bench-hot-latency.png")?;
    Ok(())
}

/// Sustained documents per second from `throughput.json`, `high_repeat` workload, no-cache
/// conversion against anydoc. The cached configurations are orders of magnitude faster and are
/// in the table on the benchmarks page, not on this linear scale.
fn chart_throughput(report: &Value, date: &str) -> Result<(), Box<dyn Error>> {
    let levels: Vec<String> = report["workers"]
        .as_array()
        .map(|workers| {
            workers
                .iter()
                .filter_map(|w| w.as_u64())
                .map(|w| w.to_string())
                .collect()
        })
        .unwrap_or_default();
    // Workers as categorical labels: a bar mark needs a Discrete X scale.
    let mut x: Vec<&str> = Vec::new();
    let mut y: Vec<f64> = Vec::new();
    let mut tool: Vec<&str> = Vec::new();
    for (config, label) in [("superdocuments_nofold", "superdocuments"), ("anydoc", "anydoc")] {
        for level in &levels {
            let wanted = level.parse::<u64>().ok();
            let row = rows(report).into_iter().find(|row| {
                text(row, "config") == config
                    && text(row, "workload") == "high_repeat"
                    && row["n_workers"].as_u64() == wanted
            });
            if let Some(value) = row.and_then(|row| number(row, "throughput_docs_per_sec")) {
                x.push(level.as_str());
                y.push(value);
                tool.push(label);
            }
        }
    }
    let title = format!("Sustained throughput, no cache ({date})");
    chart!(x, y, tool)?
        .mark_bar()?
        .encode((
            alt::x("x").with_label("concurrent workers"),
            alt::y("y").with_label("docs/sec, sum across workers (higher is better)"),
            alt::color("tool"),
        ))?
        .with_title(&title)
        .save("../../docs/img/bench-throughput.png")?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = rerun_dir()?;
    let date = dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("the rerun directory has no name")?
        .to_string();
    let pdf_text = load(&dir, "pdf-text.json")?;
    let documents = load(&dir, "documents.json")?;
    let throughput = load(&dir, "throughput.json")?;
    let fixtures = pdf_text["fixtures"].as_u64().unwrap_or(0);
    chart_pdf_cer(&pdf_text, &date, fixtures)?;
    chart_pdf_latency(&pdf_text, &date, fixtures)?;
    chart_hot_latency(&documents, &date)?;
    chart_throughput(&throughput, &date)?;
    println!(
        "wrote bench-pdf-cer.png, bench-pdf-latency.png, bench-hot-latency.png, bench-throughput.png into docs/img/ from {}",
        dir.display()
    );
    Ok(())
}
