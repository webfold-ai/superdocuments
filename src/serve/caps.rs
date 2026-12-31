//! `GET /capabilities`: the one place a client learns what this build does.
//!
//! It names every source kind (wired or a follow-up), the formats, the caps in
//! force, the chunker's wiring state and the store kind. A test checks that
//! every route in the committed OpenAPI document appears here as implemented.

use serde_json::{json, Value};

use crate::serve::state::AppState;

/// The document extensions the library reads today.
pub const INPUT_FORMATS: &[&str] = &[
    "pdf",
    "docx",
    "docm",
    "doc",
    "dot",
    "pptx",
    "xlsx",
    "xlsm",
    "xlsb",
    "xls",
    "ods",
    "odt",
    "odp",
    "epub",
    "rtf",
    "csv",
    "tex",
    "latex",
    "ltx",
    "bib",
    "bibtex",
    "mml",
    "mathml",
    "gz",
    "tgz",
    "tar",
    "html",
    "htm",
    "xhtml",
    "rst",
    "rest",
    "vtt",
    "webvtt",
    "ics",
    "ical",
    "icalendar",
    "ifb",
    "eml",
    "txt",
    "md",
    "markdown",
];

/// The routes this build implements, as (method, path).
pub const IMPLEMENTED_ROUTES: &[(&str, &str)] = &[
    ("get", "/health"),
    ("get", "/ready"),
    ("get", "/version"),
    ("get", "/capabilities"),
    ("get", "/openapi.json"),
    ("post", "/v1/convert/source"),
    ("post", "/v1/convert/file"),
    ("get", "/v1/status/poll/{id}"),
    ("get", "/v1/result/{id}"),
    ("post", "/v1/batch"),
    ("post", "/v1/chunk/{token_limit}"),
    ("post", "/mcp"),
];

/// Source kinds that are named but not wired in this build.
pub const FOLLOW_UP_SOURCE_KINDS: &[&str] = &["s3", "gcs", "azure_blob", "google_drive"];

/// The capabilities document.
pub fn capabilities(state: &AppState) -> Value {
    let settings = &state.settings;
    let engine = &state.engine;
    let chunker_wired = engine.chunker.is_wired();
    json!({
        "service": "superdocuments-serve",
        "version": env!("CARGO_PKG_VERSION"),
        "git_sha": env!("SUPERDOCUMENTS_GIT_SHA"),
        "engine": {
            "kind": "in-process",
            "library": "superdocuments",
            "python": false,
            "model_weights": false,
        },
        "store": {
            "kind": "in-process",
            "note": "a bounded map with a TTL, a size cap and a stored-results budget; a Redis-backed store is a follow-up",
            "job_ttl_secs": settings.job_ttl_secs,
            "max_jobs_stored": settings.max_jobs_stored,
            "max_concurrent_jobs": settings.max_concurrent_jobs,
            "max_stored_result_bytes": settings.max_stored_result_bytes,
            "single_use_results": settings.single_use_results,
        },
        "chunker": {
            "wired": chunker_wired,
            "route": "/v1/chunk/{token_limit}",
            "error_code": if chunker_wired { Value::Null } else { json!("chunker_not_wired") },
            "token_limit_default": settings.chunk_token_limit,
            "heading_context_default": settings.chunk_heading_context,
            "binding": "the library's heading-aware chunker (Orca item 369) over the Markdown projection; a build without the docling feature keeps the 501 stub",
        },
        "source_kinds": source_kinds(),
        "input_formats": INPUT_FORMATS,
        "output_formats": crate::convert_options::Output::ALL
            .iter()
            .map(|output| output.as_str())
            .collect::<Vec<_>>(),
        "caps": {
            "max_request_body_bytes": settings.max_request_body_bytes,
            "max_pages": settings.max_pages,
            "max_concurrent_jobs": settings.max_concurrent_jobs,
            "max_source_bytes": settings.max_source_bytes,
            "max_result_bytes": settings.max_result_bytes,
            "max_stored_result_bytes": settings.max_stored_result_bytes,
            "max_batch_requests": settings.max_batch_requests,
            "sync_wait_secs": settings.sync_wait_secs,
            "fetch_timeout_secs": settings.fetch_timeout_secs,
            "max_redirect_hops": settings.max_redirect_hops,
        },
        "http_source": {
            "allow_private_addresses": settings.allow_private_addresses,
            "max_redirect_hops": settings.max_redirect_hops,
            "note": "http(s) only; the host is resolved and loopback, private (RFC 1918), link-local, unspecified, the whole this-network block, multicast and carrier-grade NAT addresses, and the IPv6 forms (unique-local, link-local, and the IPv4-mapped, IPv4-compatible and NAT64 embeddings classified as their embedded IPv4 address), are refused on every hop - including redirect targets - unless allow_private_addresses is set, which never allows this-network or carrier-grade NAT",
        },
        "auth": {
            "scheme": "X-Api-Key",
            "anonymous_allowed": settings.allow_anonymous,
            "keys_configured": engine.keys.len(),
        },
        "endpoints": IMPLEMENTED_ROUTES
            .iter()
            .map(|(method, path)| json!({ "method": method.to_uppercase(), "path": path, "implemented": true }))
            .collect::<Vec<_>>(),
        "follow_ups": follow_ups(),
    })
}

fn source_kinds() -> Vec<Value> {
    let mut kinds = vec![
        json!({ "kind": "dataset", "wired": std::env::var_os("SUPERDOCUMENTS_DATASET_ORIGIN").is_some() && std::env::var_os("SUPERDOCUMENTS_DATASET_REPO").is_some() && std::env::var_os("SUPERDOCUMENTS_DATASET_TOKEN").is_some(), "note": "one operator-configured Lorelake dataset; immutable SHA-256 revision and file digest required; no redirects" }),
        json!({ "kind": "http", "wired": true, "note": "fetches an http(s) URL bounded by max_source_bytes and fetch_timeout_secs; optional full sha256 pin and filename for immutable CID URLs, with an address-class guard on every hop (loopback, private, link-local, unspecified, this-network, multicast and carrier-grade NAT refused unless allow_private_addresses is set)" }),
        json!({ "kind": "file", "wired": true, "note": "reads a relative path under an allowed_file_roots entry; `..`, absolute paths and symlinks outside a root are refused" }),
    ];
    for kind in FOLLOW_UP_SOURCE_KINDS {
        kinds.push(json!({
            "kind": kind,
            "wired": false,
            "follow_up": true,
            "error_code": "source_kind_not_supported",
            "note": "named as a follow-up; a request for it is refused with source_kind_not_supported",
        }));
    }
    kinds
}

fn follow_ups() -> Vec<Value> {
    vec![
        json!({ "what": "s3, gcs, azure_blob and google_drive sources", "why": "not in this slice" }),
        json!({ "what": "a Redis-backed job store", "why": "docling's scaling shape; this slice is one process" }),
    ]
}
