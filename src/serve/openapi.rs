//! The committed OpenAPI 3 contract, served byte for byte at `/openapi.json`.
//!
//! The document is written before the handlers and checked against them: a
//! test compares the served bytes with the committed file, and another checks
//! that every path in it is implemented (or named in `/capabilities`).

/// The contract, embedded at compile time from the committed file.
pub const OPENAPI: &str = include_str!("../../openapi/superdocuments-serve.openapi.json");
