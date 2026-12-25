//! The docling-json render's determinism oracle (Orca item 798): the same
//! input rendered twice must re-read field for field with zero differing
//! reads — in one process, and across two threads.
//!
//! The instability this guards was found by the item 370 review's bbox probe:
//! the rotated-15deg PDF fixture's docling-json moved between runs (1,440 /
//! 1,442 / 1,440 compact characters in one process, 1,438 / 1,440 / 1,440 in a
//! second; PDF plus docling-json only). The cause, named from the differing
//! renders: the graph's Transcode geometry overlay picked its fallback bbox
//! with `HashMap::values().next()`, whose iteration order std randomises per
//! map instance, so every render handed the regions a different span's box.
//! The fix — the first non-empty span in Transcode's own order — lives at that
//! layer, in `overlay_transcode_geometry` (`src/graph.rs`); float formatting
//! is not implicated (serde_json writes an `f64` with its shortest round-trip
//! digits, so the same pick is byte-identical).
//!
//! Mutation receipt (run on the branch before the fix was restored): with the
//! unordered pick re-introduced this oracle went red in one process
//! (`differing reads: 4` at `$.texts[*].prov[0].bbox.{b,l,r,t}`); on restore it
//! went green again. The cross-process half of the oracle is a documented
//! bench step beside the PR: the library's `docling_export` example rendered
//! twice, outputs diffed byte for byte.

#![cfg(feature = "docling")]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rotated-15deg.pdf")
}

fn render_from_path() -> serde_json::Value {
    let document = superdocuments::docling::convert_path(&fixture()).expect("fixture converts");
    document.export_to_dict()
}

fn render_from_bytes() -> serde_json::Value {
    let bytes = std::fs::read(fixture()).expect("fixture readable");
    let document = superdocuments::docling::convert_bytes("pdf", &bytes, "rotated-15deg.pdf")
        .expect("fixture converts");
    document.export_to_dict()
}

/// Every leaf read of a document, as `path -> JSON text`, so two renders can
/// be compared read by read instead of as one opaque string.
fn leaves(value: &serde_json::Value, path: &str, out: &mut BTreeMap<String, String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                leaves(child, &format!("{path}.{key}"), out);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                leaves(child, &format!("{path}[{index}]"), out);
            }
        }
        other => {
            out.insert(path.to_string(), other.to_string());
        }
    }
}

/// The differing reads between two renders, as `path: left -> right` lines.
/// Zero lines is the oracle: the same input twice, zero differing reads.
fn differing_reads(first: &serde_json::Value, second: &serde_json::Value) -> Vec<String> {
    let mut left = BTreeMap::new();
    let mut right = BTreeMap::new();
    leaves(first, "$", &mut left);
    leaves(second, "$", &mut right);
    let paths: BTreeSet<&String> = left.keys().chain(right.keys()).collect();
    paths
        .into_iter()
        .filter(|path| left.get(*path) != right.get(*path))
        .map(|path| {
            format!(
                "{path}: {:?} -> {:?}",
                left.get(path).map(String::as_str).unwrap_or("<absent>"),
                right.get(path).map(String::as_str).unwrap_or("<absent>")
            )
        })
        .collect()
}

/// The oracle must not pass vacuously: the fixture's docling-json really
/// carries the geometry the instability lived in.
fn assert_oracle_input_exercises_geometry(document: &serde_json::Value) {
    let mut reads = BTreeMap::new();
    leaves(document, "$", &mut reads);
    assert!(
        reads.keys().any(|path| path.contains(".pages.")),
        "no pages in the render"
    );
    assert!(
        reads.keys().any(|path| path.contains(".prov[0].bbox.")),
        "no bbox provenance in the render"
    );
}

#[test]
fn same_input_twice_in_one_process_reads_identically() {
    let first = render_from_path();
    let second = render_from_path();
    assert_oracle_input_exercises_geometry(&first);
    let diffs = differing_reads(&first, &second);
    assert!(
        diffs.is_empty(),
        "the same input re-read differently in one process ({} differing reads):\n{}",
        diffs.len(),
        diffs.join("\n")
    );
    let one = superdocuments::docling::convert_path(&fixture())
        .unwrap()
        .to_json();
    let two = superdocuments::docling::convert_path(&fixture())
        .unwrap()
        .to_json();
    assert_eq!(one, two, "the compact JSON bytes moved between renders");
}

#[test]
fn same_input_in_two_threads_reads_identically() {
    let (first, second) = std::thread::scope(|scope| {
        let left = scope.spawn(render_from_path);
        let right = scope.spawn(render_from_path);
        (left.join().unwrap(), right.join().unwrap())
    });
    let diffs = differing_reads(&first, &second);
    assert!(
        diffs.is_empty(),
        "the same input re-read differently across threads ({} differing reads):\n{}",
        diffs.len(),
        diffs.join("\n")
    );
}

#[test]
fn the_no_geometry_entry_point_reads_identically_too() {
    // `convert_bytes` has no path, so no Transcode geometry overlay - it must
    // still be stable, and the oracle covers it so a future regression in the
    // markdown-projected graph cannot hide behind the geometry fix.
    let first = render_from_bytes();
    let second = render_from_bytes();
    let diffs = differing_reads(&first, &second);
    assert!(
        diffs.is_empty(),
        "convert_bytes re-read differently ({} differing reads):\n{}",
        diffs.len(),
        diffs.join("\n")
    );
}
