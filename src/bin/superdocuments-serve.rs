//! The `superdocuments-serve` HTTP conversion service.
//!
//! ```text
//! superdocuments-serve [--settings FILE] [--bind ADDR] [--allow-anonymous]
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use superdocuments::serve::http::app;
use superdocuments::serve::settings::Settings;
use superdocuments::serve::{AppState, Engine};

const USAGE: &str = "\
usage: superdocuments-serve [--settings FILE] [--bind ADDR] [--allow-anonymous]

  --settings FILE    read settings from FILE (default: $SUPERDOCUMENTS_SERVE_SETTINGS,
                     else ./superdocuments-serve.toml, else built-in defaults)
  --bind ADDR        listen on ADDR (overrides the `bind` setting)
  --allow-anonymous  serve without X-Api-Key (local development ONLY)
  -h, --help         print this help
  -V, --version      print the version
";

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("superdocuments-serve: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut settings_path: Option<PathBuf> = None;
    let mut bind: Option<String> = None;
    let mut allow_anonymous = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!(
                    "superdocuments-serve {} ({})",
                    env!("CARGO_PKG_VERSION"),
                    env!("SUPERDOCUMENTS_GIT_SHA")
                );
                return Ok(());
            }
            "--settings" => {
                index += 1;
                settings_path = Some(PathBuf::from(
                    args.get(index).ok_or("--settings needs a FILE")?,
                ));
            }
            "--bind" => {
                index += 1;
                bind = Some(args.get(index).ok_or("--bind needs an ADDR")?.clone());
            }
            "--allow-anonymous" => allow_anonymous = true,
            other => return Err(format!("unknown argument {other:?}\n\n{USAGE}")),
        }
        index += 1;
    }
    let mut settings = Settings::load(settings_path.as_deref())?;
    if let Some(bind) = bind {
        settings.bind = bind;
    }
    if allow_anonymous {
        settings.allow_anonymous = true;
    }
    if settings.allow_anonymous {
        eprintln!("superdocuments-serve: allow_anonymous is on; this is for a local laptop ONLY");
    }
    let engine = Engine::new(&settings)?;
    let state = AppState::new(settings.clone(), engine);
    let listener = tokio::net::TcpListener::bind(&settings.bind)
        .await
        .map_err(|error| format!("cannot listen on {}: {error}", settings.bind))?;
    let address = listener
        .local_addr()
        .map(|address| address.to_string())
        .unwrap_or_else(|_| settings.bind.clone());
    eprintln!(
        "superdocuments-serve {} listening on http://{address}",
        env!("CARGO_PKG_VERSION")
    );
    axum::serve(listener, app(Arc::clone(&state)))
        .with_graceful_shutdown(shutdown())
        .await
        .map_err(|error| format!("server error: {error}"))
}

async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
