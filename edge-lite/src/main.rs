use std::io::{Read, Write};
use superdocuments_edge_lite::{convert, Error, Format, MAX_INPUT};
fn main() {
    let Some(format) = std::env::args().nth(1).and_then(|s| Format::parse(&s)) else {
        std::process::exit(Error::Unsupported.code() as i32)
    };
    let mut bytes = Vec::new();
    if std::io::stdin()
        .take((MAX_INPUT + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
    {
        std::process::exit(Error::InvalidInput.code() as i32)
    }
    match convert(format, &bytes) {
        Ok(md) => {
            std::io::stdout().write_all(md.as_bytes()).expect("stdout");
        }
        Err(e) => std::process::exit(e.code() as i32),
    }
}
