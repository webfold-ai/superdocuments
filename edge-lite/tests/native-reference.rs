// Test-only source slice of the exact pre-change document::convert_bytes
// match arms. Not full superdocuments build, and not used at the edge.
#![allow(dead_code, unused_imports)]
#[path="../src/html_core.rs"] mod html;
#[path="../../src/ast.rs"] mod ast;
#[path="../../src/mdwrite.rs"] mod mdwrite;
#[path="../../src/mathml.rs"] mod mathml;
#[path="../../src/text_documents.rs"] mod text_documents;
#[path="../../src/webvtt.rs"] mod webvtt;
#[path="../../src/ical.rs"] mod ical;
use std::io::{Read,Write};
fn main() {
 let ext=std::env::args().nth(1).expect("format");
 let mut data=Vec::new();std::io::stdin().read_to_end(&mut data).unwrap();
 let out=match ext.as_str(){
  "txt"|"md"=>Ok(String::from_utf8_lossy(&data).into_owned()),
  "csv"=>{let decoded=text_documents::decode_csv(&data).unwrap();text_documents::csv_rows(&decoded,text_documents::csv_delimiter(&decoded)).map(|rows|text_documents::markdown_table(&rows))},
  "html"=>Ok(html::reader::to_markdown_document(&data)),
  "vtt"=>webvtt::to_markdown(&data),
  "ics"=>ical::to_markdown(&data),
  _=>Err("unsupported".to_string())
 }.unwrap();
 std::io::stdout().write_all(out.as_bytes()).unwrap();
}
