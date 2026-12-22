//! Source resolution: an `http` URL (fetched) or a `file` path under a
//! configured allowed root (read).
//!
//! The other docling source kinds (`s3`, `gcs`, `azure_blob`, `google_drive`)
//! are named follow-ups: a request for them is refused with
//! `source_kind_not_supported`, and `/capabilities` lists them as not wired.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::http::StatusCode;

use crate::serve::error::ApiError;
use crate::serve::state::AppState;

/// The bytes of a resolved source, with the name the converter sees.
#[derive(Debug, Clone)]
pub struct FetchedSource {
    /// The document bytes.
    pub bytes: Vec<u8>,
    /// The name used for extension detection and DoclingDocument provenance.
    pub filename: String,
    /// `http` or `file`.
    pub kind: &'static str,
}

/// Resolve one source description. `params` is the request's source object
/// (for example `{"kind": "http", "url": "..."}`).
pub async fn resolve_source(
    state: &Arc<AppState>,
    kind: &str,
    params: &serde_json::Map<String, serde_json::Value>,
) -> Result<FetchedSource, ApiError> {
    match kind {
        "http" => {
            let url = params
                .get("url")
                .and_then(|value| value.as_str())
                .ok_or_else(|| ApiError::invalid("an http source needs a `url` string"))?;
            fetch_http(state, url).await
        }
        "file" => {
            let path = params
                .get("path")
                .and_then(|value| value.as_str())
                .ok_or_else(|| ApiError::invalid("a file source needs a `path` string"))?;
            read_file(state, path)
        }
        "s3" | "gcs" | "azure_blob" | "google_drive" => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "source_kind_not_supported",
            format!(
                "source kind {kind:?} is a named follow-up, not wired in this build; \
                 this build serves `http` and `file` (see /capabilities)"
            ),
        )),
        other => Err(ApiError::invalid(format!(
            "unknown source kind {other:?}; this build serves `http` and `file`"
        ))),
    }
}

/// Fetch an `http(s)` URL, bounded by `max_source_bytes` and
/// `fetch_timeout_secs`.
pub async fn fetch_http(state: &Arc<AppState>, url: &str) -> Result<FetchedSource, ApiError> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(ApiError::invalid(
            "an http source url must start with http:// or https://",
        ));
    }
    let settings = &state.settings;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(settings.fetch_timeout_secs))
        .user_agent(concat!("superdocuments-serve/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                format!("cannot build the http client: {error}"),
            )
        })?;
    let response = client.get(url).send().await.map_err(|error| {
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "upstream_fetch_failed",
            format!("fetching the source failed: {error}"),
        )
    })?;
    if !response.status().is_success() {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "upstream_fetch_failed",
            format!("the source answered HTTP {}", response.status().as_u16()),
        ));
    }
    if let Some(length) = response.content_length() {
        if length as usize > settings.max_source_bytes {
            return Err(ApiError::body_too_large(
                settings.max_source_bytes,
                Some(length as usize),
            ));
        }
    }
    let mut bytes = Vec::new();
    let mut response = response;
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "upstream_fetch_failed",
            format!("reading the source failed: {error}"),
        )
    })? {
        if bytes.len() + chunk.len() > settings.max_source_bytes {
            return Err(ApiError::body_too_large(
                settings.max_source_bytes,
                Some(bytes.len() + chunk.len()),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    let filename = url_filename(url);
    Ok(FetchedSource {
        bytes,
        filename,
        kind: "http",
    })
}

/// Read a `file` source: a relative path under one of `allowed_file_roots`.
///
/// The path is refused when it is absolute, when it holds a `..` component, or
/// when it resolves (after symlinks) outside every allowed root.
pub fn read_file(state: &Arc<AppState>, path: &str) -> Result<FetchedSource, ApiError> {
    let settings = &state.settings;
    if settings.allowed_file_roots.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "file_source_disabled",
            "no allowed_file_roots are configured, so file sources are disabled",
        ));
    }
    let requested = Path::new(path);
    if requested.is_absolute() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_source_path",
            "a file source path must be relative to an allowed root, not absolute",
        ));
    }
    if requested.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_source_path",
            "a file source path must not contain `..`, a root, or a prefix",
        ));
    }
    let mut refusal = None;
    for root in &settings.allowed_file_roots {
        let root = root.canonicalize().map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                format!("allowed_file_roots entry {}: {error}", root.display()),
            )
        })?;
        let candidate = root.join(requested);
        let resolved = match candidate.canonicalize() {
            Ok(resolved) => resolved,
            Err(error) => {
                refusal = Some(format!("{}: {error}", candidate.display()));
                continue;
            }
        };
        if !resolved.starts_with(&root) {
            continue;
        }
        let bytes = std::fs::read(&resolved).map_err(|error| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "source_read_failed",
                format!("reading the source failed: {error}"),
            )
        })?;
        return Ok(FetchedSource {
            bytes,
            filename: resolved.to_string_lossy().into_owned(),
            kind: "file",
        });
    }
    Err(ApiError::new(
        StatusCode::BAD_REQUEST,
        "invalid_source_path",
        match refusal {
            Some(detail) => format!("the source is not a readable file: {detail}"),
            None => "the source resolves outside every allowed root".to_string(),
        },
    ))
}

/// The filename a URL suggests: the last segment of its path, else `download`.
fn url_filename(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    let path = path.split_once('/').map(|(_, path)| path).unwrap_or("");
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if last.is_empty() {
        "download".to_string()
    } else {
        last.to_string()
    }
}

/// Canonicalise a root for display in `/capabilities` (never a secret).
pub fn display_root(root: &Path) -> String {
    let root: PathBuf = root.to_path_buf();
    root.canonicalize()
        .unwrap_or(root)
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_filename_is_its_last_segment() {
        assert_eq!(
            url_filename("https://example.org/a/report.pdf?x=1"),
            "report.pdf"
        );
        assert_eq!(url_filename("https://example.org/a/"), "a");
        assert_eq!(url_filename("https://example.org"), "download");
    }
}
