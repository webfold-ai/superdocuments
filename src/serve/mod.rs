//! The HTTP conversion service and the MCP server over the library's
//! conversion API (Orca item 370).
//!
//! One conversion path serves every face: [`convert::convert_document`] is what
//! the HTTP handlers call, what the MCP tools call, and what the contract test
//! compares against [`crate::convert_options::convert_bytes_with`]. There is no
//! second renderer here.
//!
//! The OpenAPI contract is committed at
//! `openapi/superdocuments-serve.openapi.json` and served byte for byte at
//! `/openapi.json`; it is written before (and checked against) the handlers.

pub mod auth;
pub mod caps;
pub mod chunk;
pub mod convert;
pub mod error;
pub mod fetch;
pub mod http;
pub mod jobs;
pub mod mcp;
pub mod openapi;
pub mod settings;
pub mod state;

pub use state::{AppState, Engine};
