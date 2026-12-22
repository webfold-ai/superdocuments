//! The MCP face: two tools (`convert`, `chunk`) over the same handler module
//! the HTTP routes call.
//!
//! Transport: streamable HTTP at `POST /mcp` on the service's port (same
//! `X-Api-Key` layer), and a stdio face in the `superdocuments-mcp` binary.
//! Protocol: the current MCP revision is `2026-07-28` (stateless discovery via
//! `server/discover`); this server also answers the earlier `initialize`
//! handshake so existing clients work. Read: modelcontextprotocol.io /
//! github.com/modelcontextprotocol/modelcontextprotocol, `schema/2026-07-28`.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::serve::convert::{
    chunk_request, convert_source, convert_upload, ChunkRequest, ConvertOptionsSpec,
    ConvertSourceRequest, SourceSpec, Upload,
};
use crate::serve::error::ApiError;
use crate::serve::state::AppState;

/// The protocol revisions this server speaks, newest first.
pub const PROTOCOL_VERSIONS: &[&str] = &[
    "2026-07-28",
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];

/// The revision answered when a client names none.
pub const FALLBACK_VERSION: &str = "2025-06-18";

/// The MCP `convert` tool.
pub const CONVERT_TOOL: &str = "convert";
/// The MCP `chunk` tool.
pub const CHUNK_TOOL: &str = "chunk";

/// The tool list `tools/list` returns.
pub fn tools() -> Value {
    json!([
        {
            "name": CONVERT_TOOL,
            "description": "Convert a document to Markdown, the DoclingDocument JSON or Doctags. Give either a `source` ({kind: http|file, ...}) or the document's `content` with a `filename`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {
                        "type": "object",
                        "description": "A source: {kind: \"http\", url} or {kind: \"file\", path}. s3/gcs/azure_blob/google_drive are follow-ups.",
                        "properties": {
                            "kind": { "type": "string", "enum": ["http", "file", "s3", "gcs", "azure_blob", "google_drive"] },
                            "url": { "type": "string" },
                            "path": { "type": "string" }
                        },
                        "required": ["kind"]
                    },
                    "content": { "type": "string", "description": "The document itself (text)" },
                    "filename": { "type": "string", "description": "The document's name, for extension detection and provenance" },
                    "output": { "type": "string", "enum": ["markdown", "docling-json", "doctags"], "default": "markdown" },
                    "pretty": { "type": "boolean", "default": false },
                    "ocr": { "type": "boolean", "default": false },
                    "extension": { "type": "string" }
                }
            }
        },
        {
            "name": CHUNK_TOOL,
            "description": "Split a document into token-limited chunks carrying heading context. Give either a `source` or the document's `content` with a `filename`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {
                        "type": "object",
                        "properties": {
                            "kind": { "type": "string", "enum": ["http", "file", "s3", "gcs", "azure_blob", "google_drive"] },
                            "url": { "type": "string" },
                            "path": { "type": "string" }
                        },
                        "required": ["kind"]
                    },
                    "content": { "type": "string" },
                    "filename": { "type": "string" },
                    "token_limit": { "type": "integer", "minimum": 1, "default": 512 },
                    "heading_context": { "type": "boolean", "default": true }
                }
            }
        }
    ])
}

/// Dispatch one JSON-RPC message. `None` means it was a notification (no
/// response is written).
pub async fn dispatch(state: &Arc<AppState>, request: Value) -> Option<Value> {
    let id = request.get("id").cloned();
    let method = request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // A notification (no id) never gets a response.
    let id = id?;
    let response = match method {
        "initialize" => {
            let requested = request
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(FALLBACK_VERSION);
            let version = if PROTOCOL_VERSIONS.contains(&requested) {
                requested
            } else {
                FALLBACK_VERSION
            };
            ok(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "superdocuments-mcp",
                        "title": "superdocuments",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": "convert turns a document into Markdown, DoclingDocument JSON or Doctags; chunk splits a document into token-limited chunks with heading context."
                }),
            )
        }
        "server/discover" => ok(
            id,
            json!({
                "supportedVersions": PROTOCOL_VERSIONS,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "superdocuments-mcp",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "resultType": "complete",
                "cacheScope": "public",
                "ttlMs": 0,
            }),
        ),
        "ping" => ok(id, json!({})),
        "tools/list" => ok(id, json!({ "tools": tools(), "resultType": "complete" })),
        "tools/call" => {
            let name = request
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = request
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call_tool(state, name, arguments).await {
                Ok(text) => ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": false,
                        "resultType": "complete",
                    }),
                ),
                Err(error) => ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": json!({ "error": { "code": error.code, "message": error.message } }).to_string() }],
                        "isError": true,
                        "resultType": "complete",
                    }),
                ),
            }
        }
        other => error(id, -32601, format!("method {other:?} is not supported")),
    };
    Some(response)
}

async fn call_tool(
    state: &Arc<AppState>,
    name: &str,
    arguments: Value,
) -> Result<String, ApiError> {
    let options = ConvertOptionsSpec {
        output: arguments
            .get("output")
            .and_then(Value::as_str)
            .map(str::to_string),
        pretty: arguments.get("pretty").and_then(Value::as_bool),
        ocr: arguments.get("ocr").and_then(Value::as_bool),
        extension: arguments
            .get("extension")
            .and_then(Value::as_str)
            .map(str::to_string),
        ..ConvertOptionsSpec::default()
    };
    match name {
        CONVERT_TOOL => {
            if let Some(source) = arguments.get("source") {
                let source: SourceSpec = serde_json::from_value(source.clone())
                    .map_err(|error| ApiError::invalid(format!("invalid source: {error}")))?;
                let conversion = convert_source(
                    state,
                    &ConvertSourceRequest {
                        source,
                        options,
                        asynchronous: false,
                        wait_secs: None,
                    },
                )
                .await?;
                Ok(conversion.body)
            } else if let Some(content) = arguments.get("content").and_then(Value::as_str) {
                let conversion = convert_upload(
                    state,
                    Upload {
                        bytes: content.as_bytes().to_vec(),
                        filename: arguments
                            .get("filename")
                            .and_then(Value::as_str)
                            .unwrap_or("upload.md")
                            .to_string(),
                        options,
                    },
                )?;
                Ok(conversion.body)
            } else {
                Err(ApiError::invalid(
                    "the convert tool needs `source` or `content`",
                ))
            }
        }
        CHUNK_TOOL => {
            let source = arguments
                .get("source")
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .map_err(|error| ApiError::invalid(format!("invalid source: {error}")))?;
            let request = ChunkRequest {
                source,
                content: arguments
                    .get("content")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                filename: arguments
                    .get("filename")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                options,
                heading_context: arguments.get("heading_context").and_then(Value::as_bool),
            };
            let token_limit = arguments
                .get("token_limit")
                .and_then(Value::as_u64)
                .map(|value| value as u32);
            let response = chunk_request(state, &request, token_limit).await?;
            Ok(response.to_json().to_string())
        }
        other => Err(ApiError::invalid(format!(
            "unknown tool {other:?}; this server has `convert` and `chunk`"
        ))),
    }
}

fn ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
