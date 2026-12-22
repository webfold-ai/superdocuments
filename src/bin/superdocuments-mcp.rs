//! The `superdocuments-mcp` stdio face: newline-delimited JSON-RPC on stdin and
//! stdout, for a local pi extension or any stdio MCP client.
//!
//! The same tools are served over HTTP at `POST /mcp` by
//! `superdocuments-serve`; this binary is the local face.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use superdocuments::serve::mcp::dispatch;
use superdocuments::serve::settings::Settings;
use superdocuments::serve::{AppState, Engine};

const USAGE: &str = "\
usage: superdocuments-mcp [--settings FILE]

Reads newline-delimited JSON-RPC from stdin and writes one response line per
request to stdout. The tools are `convert` and `chunk`. Settings are shared with
superdocuments-serve (see docs/SERVE.md).
";

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("superdocuments-mcp: cannot start the runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("superdocuments-mcp: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut settings_path: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            "--settings" => {
                index += 1;
                settings_path = Some(PathBuf::from(
                    args.get(index).ok_or("--settings needs a FILE")?,
                ));
            }
            other => return Err(format!("unknown argument {other:?}\n\n{USAGE}")),
        }
        index += 1;
    }
    let settings = Settings::load(settings_path.as_deref())?;
    let engine = Engine::new(&settings)?;
    let state = AppState::new(settings, engine);

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line.map_err(|error| format!("reading stdin: {error}"))?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let request: serde_json::Value = match serde_json::from_str(line) {
            Ok(request) => request,
            Err(error) => {
                // A parse error has no id to answer to; report it and continue.
                eprintln!("superdocuments-mcp: ignoring an invalid JSON-RPC line: {error}");
                continue;
            }
        };
        if let Some(response) = dispatch(&state, request).await {
            let text = serde_json::to_string(&response)
                .map_err(|error| format!("writing the response: {error}"))?;
            writeln!(stdout, "{text}").map_err(|error| format!("writing stdout: {error}"))?;
            stdout
                .flush()
                .map_err(|error| format!("flushing stdout: {error}"))?;
        }
    }
    Ok(())
}
