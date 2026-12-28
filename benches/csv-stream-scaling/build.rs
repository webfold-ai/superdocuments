//! Compile exact CSV functions from the owning source without building every
//! Superdocuments format. The wrapper selects only the production CSV arms.
//! This harness is not a full-crate release qualification.
use std::{env, fs, path::PathBuf};

fn section<'a>(source: &'a str, begin: &str, end: &str) -> &'a str {
    let at = source.find(begin).expect("CSV source section start");
    let tail = &source[at..];
    let stop = tail.find(end).expect("CSV source section end");
    &tail[..stop]
}

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join("src/document.rs");
    println!("cargo:rerun-if-changed={}", path.display());
    println!(
        "cargo:rerun-if-changed={}",
        root.join("src/csv_stream.rs").display()
    );
    let source = fs::read_to_string(path).expect("read owning CSV source");
    let old = section(&source, "fn push_table_cell(", "fn xlsx(");
    let new = section(&source, "fn is_utf16_csv(", "// ─── Streaming fold");
    let wrappers = r#"
pub fn convert_bytes(extension:&str, data:&[u8])->Result<String,String>{
    assert_eq!(extension,"csv");
    let decoded=decode_csv(data)?;
    csv_rows(&decoded,csv_delimiter(&decoded)).map(|rows|markdown_table(&rows))
}
pub fn convert_streaming<W:Write>(extension:&str,data:&[u8],out:&mut W)->Result<(),String>{
    assert_eq!(extension,"csv");
    if is_utf16_csv(data) {
        if data.len() as u64 > crate::csv_stream::CsvLimits::default().max_input_bytes {
            return Err("UTF-16 CSV exceeds legacy streaming input quota".into());
        }
        let decoded=decode_csv(data)?;
        let delimiter=csv_delimiter(&decoded);
        let rows=csv_rows(&decoded,delimiter)?;
        write_csv_rows(&rows,out)
    } else { write_utf8_csv_streaming(data,out) }
}
"#;
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("csv_document.rs"),
        format!("use std::io::{{Cursor,Write}};\n{old}\n{new}\n{wrappers}"),
    )
    .expect("write extracted source");
}
