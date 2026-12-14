//! The `superdocuments` command line interface.
//!
//! ```text
//! superdocuments convert <input> [--option value ...]
//! superdocuments options [--json]
//! ```
//!
//! The options are the typed [`superdocuments::convert_options::ConvertOptions`]
//! struct; this binary only parses them and calls the library.

use std::path::PathBuf;
use std::process::ExitCode;

use superdocuments::convert_options::{catalogue, convert_path_with, ConvertOptions, FieldKind};

const USAGE: &str = "\
usage: superdocuments convert <input> [--option value ...]
       superdocuments options [--json]

convert options:
  --output <markdown|docling-json|doctags>  output form (default: markdown)
  --pretty                                  pretty-print DoclingDocument JSON
  --ocr                                     OCR pages of a PDF that have no text layer
  --ocr-languages <codes>                   Tesseract language codes (default: eng)
  --ocr-max-pages <n>                       maximum pages to OCR (default: 20)
  --ocr-timeout-secs <n>                    wall-clock budget for OCR (default: 120)
  --ocr-workers <n>                         Tesseract processes at once (default: 1)
  --extension <ext>                         override the input extension
  -h, --help                                print this help
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let Some(command) = args.first().map(String::as_str) else {
        print!("{USAGE}");
        return Ok(());
    };
    match command {
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            Ok(())
        }
        "options" => {
            let value = catalogue();
            if args.iter().any(|arg| arg == "--json") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?
                );
            } else {
                for field in ConvertOptions::fields() {
                    let kind = match field.kind {
                        FieldKind::Bool => "switch".to_string(),
                        FieldKind::Text => "text".to_string(),
                        FieldKind::Number => "number".to_string(),
                        FieldKind::Choice(choices) => choices
                            .iter()
                            .map(|choice| choice.value)
                            .collect::<Vec<_>>()
                            .join("|"),
                    };
                    println!(
                        "--{} <{}> (default: {})  {}",
                        field.flag, kind, field.default, field.doc
                    );
                }
            }
            Ok(())
        }
        "convert" => {
            let mut input: Option<PathBuf> = None;
            let mut options = ConvertOptions::default();
            let mut index = 1;
            while index < args.len() {
                let arg = &args[index];
                if arg == "-h" || arg == "--help" {
                    print!("{USAGE}");
                    return Ok(());
                }
                if let Some(raw) = arg.strip_prefix("--") {
                    let (name, inline) = match raw.split_once('=') {
                        Some((name, value)) => (name, Some(value.to_string())),
                        None => (raw, None),
                    };
                    let field = ConvertOptions::fields()
                        .into_iter()
                        .find(|field| field.flag == name || field.name == name)
                        .ok_or_else(|| format!("unknown option: --{name}"))?;
                    let value = match inline {
                        Some(value) => value,
                        None if matches!(field.kind, FieldKind::Bool) => "true".to_string(),
                        None => {
                            index += 1;
                            args.get(index)
                                .cloned()
                                .ok_or_else(|| format!("--{name} needs a value"))?
                        }
                    };
                    options.set(field.name, &value)?;
                } else if input.is_none() {
                    input = Some(PathBuf::from(arg));
                } else {
                    return Err(format!("unexpected argument: {arg}"));
                }
                index += 1;
            }
            let input = input.ok_or_else(|| "convert needs an input file".to_string())?;
            let output = convert_path_with(&options, &input)?;
            print!("{output}");
            Ok(())
        }
        other => Err(format!("unknown command: {other}\n\n{USAGE}")),
    }
}
