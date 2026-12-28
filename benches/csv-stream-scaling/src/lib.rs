#[path = "../../../src/csv_stream.rs"]
pub mod csv_stream;

pub mod document {
    include!(concat!(env!("OUT_DIR"), "/csv_document.rs"));
}
