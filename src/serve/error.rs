//! The service's error model: one type, a named code and an HTTP status.
//!
//! Every refusal a client can see carries a stable `code` (the OpenAPI document
//! enumerates them) so a client branches on the code, never on the prose.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// One API error: a status, a stable code and a human message.
#[derive(Debug, Clone)]
pub struct ApiError {
    /// The HTTP status this error is served with.
    pub status: StatusCode,
    /// The stable machine-readable code (for example `page_limit_exceeded`).
    pub code: &'static str,
    /// The human-readable message. Never contains an API key or a key's prefix.
    pub message: String,
}

impl ApiError {
    /// Build an error from its parts.
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    /// `400 invalid_request`.
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }

    /// `401 unauthorized`.
    pub fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "a valid X-Api-Key header is required",
        )
    }

    /// `404 task_not_found`.
    pub fn task_not_found(id: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "task_not_found",
            format!("no task {id:?} (it may have expired or already been served)"),
        )
    }

    /// `413 body_too_large`.
    pub fn body_too_large(limit: usize, got: Option<usize>) -> Self {
        let got = got
            .map(|n| format!("{n} bytes"))
            .unwrap_or_else(|| "an unknown length".to_string());
        Self::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "body_too_large",
            format!("request body is {got}; the cap is {limit} bytes"),
        )
    }

    /// `422 page_limit_exceeded`.
    pub fn page_limit_exceeded(pages: usize, limit: u32) -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "page_limit_exceeded",
            format!("document has {pages} pages; the cap is {limit}"),
        )
    }

    /// `429 too_many_jobs`.
    pub fn too_many_jobs(limit: usize) -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_jobs",
            format!("the job store already holds {limit} running jobs; retry when one finishes"),
        )
    }

    /// `400 source_address_refused`.
    pub fn source_address_refused(class: &str, host: &str) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "source_address_refused",
            format!(
                "the source host {host:?} resolves to a refused address class ({class}); \
                 loopback, private, link-local, unspecified and multicast addresses, and their \
                 IPv6 forms, are refused on every hop unless the operator sets \
                 allow_private_addresses"
            ),
        )
    }

    /// `502 too_many_redirects`.
    pub fn too_many_redirects(limit: usize) -> Self {
        Self::new(
            StatusCode::BAD_GATEWAY,
            "too_many_redirects",
            format!("the source exceeded {limit} redirect hops (max_redirect_hops)"),
        )
    }

    /// `422 result_limit_exceeded`. A result is refused, never truncated: a
    /// silently cut render is wrong data, an explicit refusal is retryable.
    pub fn result_limit_exceeded(got: usize, limit: usize) -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "result_limit_exceeded",
            format!(
                "the render is {got} bytes; the max_result_bytes cap is {limit}; \
                 a result over the cap is refused, never truncated"
            ),
        )
    }

    /// `507 store_budget_exhausted`.
    pub fn store_budget_exhausted(limit: usize) -> Self {
        Self::new(
            StatusCode::INSUFFICIENT_STORAGE,
            "store_budget_exhausted",
            format!(
                "the stored-results budget ({limit} bytes) is exhausted and nothing can be \
                 evicted; retry when older results are served or expire"
            ),
        )
    }

    /// `400 batch_limit_exceeded`.
    pub fn batch_limit_exceeded(got: usize, limit: usize) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "batch_limit_exceeded",
            format!("the batch carries {got} requests; the max_batch_requests cap is {limit}"),
        )
    }

    /// `501 chunker_not_wired`.
    pub fn chunker_not_wired() -> Self {
        Self::new(
            StatusCode::NOT_IMPLEMENTED,
            "chunker_not_wired",
            "this build has no chunker bound: the library chunker lands with Orca item 369 and \
             the binding is the one-file commit that follows its merge",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(json!({
            "error": { "code": self.code, "message": self.message }
        }));
        (self.status, body).into_response()
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} ({}): {}",
            self.code,
            self.status.as_u16(),
            self.message
        )
    }
}

impl std::error::Error for ApiError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_constructor_carries_its_named_code_and_status() {
        let cases = [
            (ApiError::invalid("x"), "invalid_request", 400),
            (ApiError::unauthorized(), "unauthorized", 401),
            (ApiError::task_not_found("t"), "task_not_found", 404),
            (ApiError::body_too_large(1, None), "body_too_large", 413),
            (
                ApiError::page_limit_exceeded(2, 1),
                "page_limit_exceeded",
                422,
            ),
            (ApiError::too_many_jobs(1), "too_many_jobs", 429),
            (ApiError::chunker_not_wired(), "chunker_not_wired", 501),
            (
                ApiError::source_address_refused("loopback", "x.test"),
                "source_address_refused",
                400,
            ),
            (ApiError::too_many_redirects(5), "too_many_redirects", 502),
            (
                ApiError::result_limit_exceeded(9, 8),
                "result_limit_exceeded",
                422,
            ),
            (
                ApiError::store_budget_exhausted(1),
                "store_budget_exhausted",
                507,
            ),
            (
                ApiError::batch_limit_exceeded(9, 8),
                "batch_limit_exceeded",
                400,
            ),
        ];
        for (error, code, status) in cases {
            assert_eq!(error.code, code);
            assert_eq!(error.status.as_u16(), status);
        }
    }
}
