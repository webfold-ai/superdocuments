//! The HTTP face: the router, its handlers and the auth and body-limit layers.
//!
//! Every handler is a thin adapter over [`crate::serve::convert`] - the same
//! functions the MCP tools call.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, State};
use axum::http::{header, HeaderMap, HeaderValue, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::serve::caps;
use crate::serve::convert::{
    chunk_request, convert_source as do_convert_source, convert_upload, ChunkRequest, Conversion,
    ConvertOptionsSpec, ConvertSourceRequest, Upload,
};
use crate::serve::error::ApiError;
use crate::serve::jobs::{self, JobResult};
use crate::serve::mcp;
use crate::serve::openapi;
use crate::serve::state::AppState;

/// Build the service router.
pub fn app(state: Arc<AppState>) -> Router {
    let protected = Router::new()
        .route("/v1/convert/source", post(convert_source))
        .route("/v1/convert/file", post(convert_file))
        .route("/v1/status/poll/{id}", get(poll))
        .route("/v1/result/{id}", get(result))
        .route("/v1/batch", post(batch))
        .route("/v1/chunk/{token_limit}", post(chunk))
        .route("/mcp", post(mcp_http))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_api_key,
        ));
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/version", get(version))
        .route("/capabilities", get(capabilities))
        .route("/openapi.json", get(openapi_json))
        .merge(protected)
        .layer(DefaultBodyLimit::max(state.settings.max_request_body_bytes))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            enforce_body_limit,
        ))
        .with_state(state)
}

// ── Layers ────────────────────────────────────────────────────────────────

/// `X-Api-Key` on every protected route, unless `allow_anonymous` is set.
async fn require_api_key(
    State(state): State<Arc<AppState>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    if state.settings.allow_anonymous {
        return next.run(request).await;
    }
    let key = request
        .headers()
        .get("x-api-key")
        .and_then(|value| value.to_str().ok());
    match key {
        Some(key) if state.engine.keys.accepts(key) => next.run(request).await,
        // The refusal is fixed: it never quotes the header, valid or invalid.
        _ => ApiError::unauthorized().into_response(),
    }
}

/// Refuse a declared body over `max_request_body_bytes` with the named code
/// before the body is read (`DefaultBodyLimit` backs this up for chunked
/// bodies).
async fn enforce_body_limit(
    State(state): State<Arc<AppState>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let cap = state.settings.max_request_body_bytes;
    if let Some(length) = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
    {
        if length > cap {
            return ApiError::body_too_large(cap, Some(length)).into_response();
        }
    }
    next.run(request).await
}

// ── Operational endpoints ─────────────────────────────────────────────────

async fn health() -> Response {
    Json(json!({ "status": "ok" })).into_response()
}

async fn ready(State(state): State<Arc<AppState>>) -> Response {
    if state.engine.ready() {
        Json(json!({ "status": "ready" })).into_response()
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "status": "not ready" })),
        )
            .into_response()
    }
}

async fn version() -> Response {
    Json(json!({
        "name": env!("CARGO_PKG_NAME"),
        "version": env!("CARGO_PKG_VERSION"),
        "git_sha": env!("SUPERDOCUMENTS_GIT_SHA"),
    }))
    .into_response()
}

async fn capabilities(State(state): State<Arc<AppState>>) -> Response {
    Json(caps::capabilities(&state)).into_response()
}

async fn openapi_json() -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        openapi::OPENAPI,
    )
        .into_response()
}

// ── Conversion routes ─────────────────────────────────────────────────────

/// What one conversion request resolved to.
enum Outcome {
    Done(Conversion),
    Accepted(String),
    Failed(ApiError),
}

/// Run one conversion as a job, waiting at most `wait`. On a wait timeout the
/// job keeps running and its task id is returned.
async fn run_convert(
    state: &Arc<AppState>,
    request: ConvertSourceRequest,
    wait: Duration,
) -> Outcome {
    let asynchronous = request.asynchronous;
    let id = jobs::new_task_id();
    if let Err(error) = state.engine.jobs.admit(&id) {
        return Outcome::Failed(error);
    }
    let job_state = state.clone();
    let job_request = request.clone();
    let job_id = id.clone();
    tokio::spawn(async move {
        let result = do_convert_source(&job_state, &job_request).await;
        job_state.engine.jobs.finish(&job_id, result);
    });
    if asynchronous {
        return Outcome::Accepted(id);
    }
    match wait_for_job(state, &id, wait).await {
        Some(Ok(conversion)) => Outcome::Done(conversion),
        Some(Err(error)) => Outcome::Failed(error),
        None => Outcome::Accepted(id),
    }
}

async fn wait_for_job(state: &Arc<AppState>, id: &str, wait: Duration) -> Option<JobResult> {
    let deadline = Instant::now() + wait;
    loop {
        if let Some(result) = state.engine.jobs.take_result(id, false) {
            return Some(result);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn bounded_wait(state: &AppState, requested: Option<u64>) -> Duration {
    let seconds = requested.unwrap_or(state.settings.sync_wait_secs);
    Duration::from_secs(seconds.min(state.settings.sync_wait_secs))
}

async fn convert_source(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<ConvertSourceRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    let wait = bounded_wait(&state, request.wait_secs);
    Ok(match run_convert(&state, request, wait).await {
        Outcome::Done(conversion) => conversion_response(conversion),
        Outcome::Accepted(id) => accepted(id),
        Outcome::Failed(error) => error.into_response(),
    })
}

async fn convert_file(
    State(state): State<Arc<AppState>>,
    payload: Result<Multipart, axum::extract::multipart::MultipartRejection>,
) -> Result<Response, ApiError> {
    let mut multipart = payload.map_err(|rejection| {
        ApiError::invalid(format!("expected a multipart upload: {rejection}"))
    })?;
    let mut upload = Upload {
        bytes: Vec::new(),
        filename: "upload".to_string(),
        options: ConvertOptionsSpec::default(),
    };
    let mut have_file = false;
    while let Some(field) = multipart.next_field().await.map_err(|error| {
        ApiError::invalid(format!("reading the multipart upload failed: {error}"))
    })? {
        let name = field.name().unwrap_or_default().to_string();
        match name.as_str() {
            "file" | "files" => {
                if let Some(filename) = field.file_name() {
                    upload.filename = filename.to_string();
                }
                upload.bytes = field
                    .bytes()
                    .await
                    .map_err(|error| {
                        ApiError::invalid(format!("reading the uploaded file failed: {error}"))
                    })?
                    .to_vec();
                have_file = true;
            }
            "options" => {
                let text = field.text().await.map_err(|error| {
                    ApiError::invalid(format!("reading the options field failed: {error}"))
                })?;
                upload.options = serde_json::from_str(&text).map_err(|error| {
                    ApiError::invalid(format!("the options field is not valid JSON: {error}"))
                })?;
            }
            "output" => {
                let text = field.text().await.map_err(|error| {
                    ApiError::invalid(format!("reading the output field failed: {error}"))
                })?;
                upload.options.output = Some(text);
            }
            other => {
                return Err(ApiError::invalid(format!(
                    "unknown multipart field {other:?}; expected `file`, `options` or `output`"
                )))
            }
        }
    }
    if !have_file {
        return Err(ApiError::invalid(
            "the multipart upload has no `file` field",
        ));
    }
    Ok(conversion_response(convert_upload(&state, upload)?))
}

async fn poll(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let status = state
        .engine
        .jobs
        .status(&id)
        .ok_or_else(|| ApiError::task_not_found(&id))?;
    Ok(Json(json!({
        "task_id": status.id,
        "status": status.state,
        "error": status.error_code.map(|code| json!({ "code": code, "message": status.error_message })),
    }))
    .into_response())
}

async fn result(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let single_use = state.settings.single_use_results;
    match state.engine.jobs.take_result(&id, single_use) {
        Some(Ok(conversion)) => Ok(conversion_response(conversion)),
        Some(Err(error)) => Err(error),
        None => match state.engine.jobs.status(&id) {
            Some(status) => Err(ApiError::new(
                StatusCode::CONFLICT,
                "task_not_ready",
                format!("task {id:?} is still {}", status.state),
            )),
            None => Err(ApiError::task_not_found(&id)),
        },
    }
}

#[derive(Debug, Deserialize)]
struct BatchRequest {
    requests: Vec<ConvertSourceRequest>,
}

async fn batch(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<BatchRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(body) = payload.map_err(invalid_json)?;
    if body.requests.len() > state.settings.max_batch_requests {
        return Err(ApiError::batch_limit_exceeded(
            body.requests.len(),
            state.settings.max_batch_requests,
        ));
    }
    let mut results = Vec::with_capacity(body.requests.len());
    for (index, request) in body.requests.into_iter().enumerate() {
        let wait = bounded_wait(&state, request.wait_secs);
        results.push(match run_convert(&state, request, wait).await {
            Outcome::Done(conversion) => json!({
                "index": index,
                "status": "success",
                "content_type": conversion.content_type,
                "filename": conversion.filename,
                "body": conversion.body,
            }),
            Outcome::Accepted(id) => json!({
                "index": index,
                "status": "accepted",
                "task_id": id,
            }),
            Outcome::Failed(error) => json!({
                "index": index,
                "status": "error",
                "error": { "code": error.code, "message": error.message },
            }),
        });
    }
    Ok(Json(Value::Array(results)).into_response())
}

async fn chunk(
    State(state): State<Arc<AppState>>,
    Path(token_limit): Path<u32>,
    payload: Result<Json<ChunkRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    let response = chunk_request(&state, &request, Some(token_limit)).await?;
    Ok(Json(response.to_json()).into_response())
}

async fn mcp_http(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    match mcp::dispatch(&state, request).await {
        Some(response) => Ok(Json(response).into_response()),
        // A notification has no response.
        None => Ok(StatusCode::ACCEPTED.into_response()),
    }
}

// ── Responses ─────────────────────────────────────────────────────────────

fn invalid_json(rejection: axum::extract::rejection::JsonRejection) -> ApiError {
    ApiError::invalid(format!("invalid JSON body: {}", rejection.body_text()))
}

fn accepted(id: String) -> Response {
    (
        StatusCode::ACCEPTED,
        Json(json!({ "task_id": id, "status": "pending" })),
    )
        .into_response()
}

fn conversion_response(conversion: Conversion) -> Response {
    let mut response = Response::new(Body::from(conversion.body));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(conversion.content_type),
    );
    headers.insert(
        "x-superdocuments-output",
        HeaderValue::from_static(conversion.output.as_str()),
    );
    if let Ok(value) = HeaderValue::from_str(&header_safe(&conversion.filename)) {
        headers.insert("x-superdocuments-filename", value);
    }
    if let Ok(value) = HeaderValue::from_str(conversion.source_kind) {
        headers.insert("x-superdocuments-source-kind", value);
    }
    headers.insert(
        "x-superdocuments-elapsed-ms",
        HeaderValue::from_str(&conversion.elapsed_ms.to_string())
            .unwrap_or_else(|_| HeaderValue::from_static("0")),
    );
    response
}

/// A filename safe for a response header: printable ASCII only, no quotes or
/// control characters.
fn header_safe(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_graphic() && ch != '"' && ch != '\\' {
                ch
            } else {
                '_'
            }
        })
        .take(200)
        .collect()
}

/// Read the raw body of a request (tests and the MCP stdio face).
pub async fn body_text(body: Body) -> Result<String, ApiError> {
    let bytes = axum::body::to_bytes(body, usize::MAX)
        .await
        .map_err(|error| ApiError::invalid(format!("reading the body failed: {error}")))?;
    String::from_utf8(bytes.to_vec())
        .map_err(|error| ApiError::invalid(format!("the body is not UTF-8: {error}")))
}

/// The headers the protected routes read (kept for the tests).
pub fn api_key_header(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
}
