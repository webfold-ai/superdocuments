//! Print a file as DoclingDocument JSON, or its direct Markdown projection.
//!
//!     cargo run --example docling_export -- <file>            # Docling JSON
//!     cargo run --example docling_export -- <file> --markdown # direct Markdown
//!
//! The conformance driver (`benches/docling-contract/conformance.py`) runs both
//! modes per fixture: the JSON is validated and re-exported by docling-core, and
//! the two Markdown renderings are diffed.

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .ok_or("usage: docling_export <file> [--markdown]")?;
    let markdown = args.any(|a| a == "--markdown");
    let path = std::path::Path::new(&path);
    if markdown {
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if extension == "pdf" {
            let data = std::fs::read(path).map_err(|e| e.to_string())?;
            print!(
                "{}",
                superdocuments::pdf::extract_markdown(&data).map_err(|e| e.to_string())?
            );
        } else {
            print!("{}", superdocuments::document::convert_path(path)?);
        }
    } else {
        let document = superdocuments::docling::convert_path(path)?;
        println!("{}", document.to_json_pretty());
    }
    Ok(())
}
