//! The config builder's contract: its catalogue is derived from the typed
//! convert options, and every starting-point row is verified on a fixture.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;
use superdocuments::convert_options::{
    catalogue, convert_path_with, starting_points, ConvertOptions, Output,
};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn committed_catalogue() -> Value {
    let text = std::fs::read_to_string(manifest_dir().join("docs/builder/catalogue.js")).expect(
        "docs/builder/catalogue.js exists (regenerate it from `superdocuments options --json`)",
    );
    let body = text
        .trim()
        .strip_prefix("window.SUPERDOCUMENTS_CATALOGUE = ")
        .and_then(|rest| rest.strip_suffix(';'))
        .expect("catalogue.js is `window.SUPERDOCUMENTS_CATALOGUE = <json>;`");
    serde_json::from_str(body).expect("catalogue.js carries valid JSON")
}

/// Compare the committed builder catalogue with the catalogue derived from the
/// options struct. The error names the first option that drifted.
fn catalogue_drift(committed: &Value, generated: &Value) -> Result<(), String> {
    let committed_options = committed["options"]
        .as_array()
        .ok_or("committed catalogue has no options array")?;
    let generated_options = generated["options"]
        .as_array()
        .ok_or("generated catalogue has no options array")?;
    for option in generated_options {
        let name = option["name"].as_str().unwrap_or("?");
        match committed_options
            .iter()
            .find(|candidate| candidate["name"] == option["name"])
        {
            Some(committed_option) => {
                if committed_option != option {
                    return Err(format!(
                        "option {name} is stale: committed {committed_option}, generated {option}"
                    ));
                }
            }
            None => {
                return Err(format!(
                    "option {name} is missing from the builder catalogue"
                ))
            }
        }
    }
    for option in committed_options {
        let name = option["name"].as_str().unwrap_or("?");
        if !generated_options
            .iter()
            .any(|candidate| candidate["name"] == option["name"])
        {
            return Err(format!(
                "option {name} exists in the builder but not in ConvertOptions"
            ));
        }
    }
    if committed["starting_points"] != generated["starting_points"] {
        return Err("starting points are stale".to_string());
    }
    if committed["serve_api"] != generated["serve_api"] {
        return Err("serve_api flag is stale".to_string());
    }
    Ok(())
}

#[test]
fn builder_catalogue_matches_the_options_struct() {
    let committed = committed_catalogue();
    let generated = catalogue();
    catalogue_drift(&committed, &generated).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        committed, generated,
        "the committed catalogue is the generated one"
    );
}

#[test]
fn drift_check_fails_when_an_option_is_missing() {
    let committed = committed_catalogue();
    let generated = catalogue();
    let mut mutated = committed.clone();
    mutated["options"].as_array_mut().unwrap().remove(0);
    let error = catalogue_drift(&mutated, &generated).expect_err("a missing option is drift");
    assert!(
        error.contains("missing"),
        "unexpected drift message: {error}"
    );
}

#[test]
fn drift_check_fails_when_an_option_is_stale() {
    let committed = committed_catalogue();
    let generated = catalogue();
    let mut mutated = committed.clone();
    mutated["options"][0]["doc"] = Value::String("an old description".into());
    let error = catalogue_drift(&mutated, &generated).expect_err("a changed option is drift");
    assert!(error.contains("stale"), "unexpected drift message: {error}");
}

fn command_exists(program: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {program}"))
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[test]
fn every_starting_point_converts_its_fixture() {
    for point in starting_points() {
        if point
            .requires
            .iter()
            .any(|program| !command_exists(program))
        {
            eprintln!("skip {}: needs {}", point.class, point.requires.join(", "));
            continue;
        }
        let path = manifest_dir().join(point.fixture);
        assert!(
            path.exists(),
            "{}: fixture {} exists",
            point.class,
            point.fixture
        );
        let output = convert_path_with(&point.options, &path)
            .unwrap_or_else(|error| panic!("{}: {error}", point.class));
        assert!(
            !output.trim().is_empty(),
            "{}: produced no output",
            point.class
        );
        if !point.expect_contains.is_empty() {
            assert!(
                output.contains(point.expect_contains),
                "{}: output does not contain {:?}",
                point.class,
                point.expect_contains
            );
        }
    }
}

#[test]
fn cli_and_library_agree_on_a_fixture() {
    let path = manifest_dir().join("tests/fixtures/office/basic.docx");
    let options = ConvertOptions::default();
    let library = convert_path_with(&options, &path).expect("library conversion");
    let cli = Command::new(env!("CARGO_BIN_EXE_superdocuments"))
        .args(["convert", path.to_str().unwrap()])
        .output()
        .expect("run the CLI");
    assert!(
        cli.status.success(),
        "CLI failed: {}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&cli.stdout), library);
}

#[test]
fn serve_contract_is_not_invented_before_item_370() {
    assert_eq!(catalogue()["serve_api"], Value::Bool(false));
    assert!(superdocuments::convert_options::serve_request(&ConvertOptions::default()).is_none());
}

#[test]
fn output_choices_are_the_typed_enum() {
    for output in Output::ALL {
        assert_eq!(
            output.as_str().parse::<Output>().expect("choice parses"),
            output
        );
    }
    assert!("not-a-format".parse::<Output>().is_err());
}

#[test]
fn page_renders_every_option_from_the_catalogue() {
    let builder = manifest_dir().join("docs/builder");
    let html = std::fs::read_to_string(builder.join("index.html")).expect("index.html");
    let app = std::fs::read_to_string(builder.join("app.js")).expect("app.js");
    assert!(html.contains("catalogue.js"));
    assert!(html.contains("app.js"));
    // The page has no hand-written option list: it renders catalogue.options.
    assert!(app.contains("CATALOGUE.options"));
    let generated = catalogue();
    for option in generated["options"].as_array().unwrap() {
        let flag = option["flag"].as_str().unwrap();
        assert!(
            !html.contains(&format!("--{flag}")),
            "index.html must not hand-write the option --{flag}"
        );
    }
}

#[test]
fn static_build_includes_the_builder() {
    let build = manifest_dir().join("docs/build.sh");
    assert!(build.exists(), "docs/build.sh exists");
    let text = std::fs::read_to_string(&build).expect("build.sh");
    assert!(text.contains("builder"));
    let wrangler =
        std::fs::read_to_string(manifest_dir().join("docs/wrangler.toml")).expect("wrangler.toml");
    assert!(wrangler.contains("pages_build_output_dir"));
}
