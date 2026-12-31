//! The serve face's HTTP contract, end to end: the app is spawned on an
//! ephemeral port and driven with a real client.
#![cfg(feature = "serve")]

mod common;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use serde_json::{json, Value};
use superdocuments::convert_options::{convert_bytes_with, ConvertOptions, Output};
use superdocuments::serve::chunk::LibraryChunker;
use superdocuments::serve::fetch::{HostResolver, ResolvedHost};
use superdocuments::serve::http::app;
use superdocuments::serve::settings::Settings;
use superdocuments::serve::{AppState, Engine};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-scratch/serve-http")
        .join(name);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn state_with(
    settings: Settings,
    chunker: Arc<dyn superdocuments::serve::chunk::Chunker>,
) -> Arc<AppState> {
    let engine = Engine::with_chunker(&settings, chunker).expect("engine");
    AppState::new(settings, engine)
}

/// A state whose `http` source resolves through a test seam: `entries` maps
/// host names to (classified addresses, connect addresses). A refused class
/// in `classified` refuses the fetch before anything is dialled; `connect`
/// pins the connection (typically at a local mock) to the addresses the
/// guard checked.
fn state_with_resolver(settings: Settings, resolver: HostResolver) -> Arc<AppState> {
    let engine =
        Engine::with_resolver(&settings, Arc::new(LibraryChunker), resolver).expect("engine");
    AppState::new(settings, engine)
}

fn resolver_from(
    entries: &[(&'static str, Vec<std::net::IpAddr>, Vec<SocketAddr>)],
) -> HostResolver {
    use std::collections::HashMap;
    let map: HashMap<String, (Vec<std::net::IpAddr>, Vec<SocketAddr>)> = entries
        .iter()
        .map(|(name, classified, connect)| {
            ((*name).to_string(), (classified.clone(), connect.clone()))
        })
        .collect();
    Arc::new(move |host: &str, port: u16| match map.get(host) {
        Some((classified, connect)) => Ok(ResolvedHost {
            classified: classified.clone(),
            connect: connect.clone(),
        }),
        None => Err(format!("unresolved in the test seam: {host}:{port}")),
    })
}

/// Spawn a mock source server on an ephemeral loopback port.
async fn spawn_mock(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("mock bind");
    let address = listener.local_addr().expect("mock addr");
    tokio::spawn(async move {
        axum::serve(listener, router).await.expect("mock serve");
    });
    format!("http://{address}")
}

/// The redirect hop the address-class guard must re-classify.
async fn start_redirect() -> axum::response::Response {
    (
        StatusCode::FOUND,
        [("location", "http://private.test/secret")],
    )
        .into_response()
}

/// A raw-socket mock source: writes the exact bytes back (dripped in pieces
/// when `drip` is set, or after three seconds when it is not). No tokio io
/// features needed; the aborts surface as broken pipes and are ignored.
async fn spawn_raw_mock(response: Vec<u8>, drip: bool) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("mock bind");
    let address = listener.local_addr().expect("mock addr");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = match stream {
                Ok(stream) => stream,
                Err(_) => break,
            };
            let response = response.clone();
            std::thread::spawn(move || {
                use std::io::{Read, Write};
                let mut stream = stream;
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                if drip {
                    for piece in response.chunks(1200) {
                        std::thread::sleep(Duration::from_millis(20));
                        if stream.write_all(piece).is_err() {
                            // The fetch aborted mid-stream: done.
                            break;
                        }
                    }
                } else {
                    std::thread::sleep(Duration::from_secs(3));
                    let _ = stream.write_all(&response);
                }
                let _ = stream.flush();
            });
        }
    });
    format!("http://{address}")
}

/// A chunked HTTP response: no declared length, four 1024-byte chunks.
fn chunked_response() -> Vec<u8> {
    let chunk = vec![b'x'; 1024];
    let mut out = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
    for _ in 0..4 {
        out.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
        out.extend_from_slice(&chunk);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"0\r\n\r\n");
    out
}

/// A response that never arrives: the per-request timeout must bound the wait.
fn late_response() -> Vec<u8> {
    b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nfinally".to_vec()
}

fn anonymous() -> Settings {
    Settings {
        allow_anonymous: true,
        allowed_file_roots: vec![fixtures()],
        ..Settings::default()
    }
}

async fn spawn(state: Arc<AppState>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("addr");
    let router: Router = app(state);
    let handle = tokio::spawn(async move {
        axum::serve(listener, router).await.expect("serve");
    });
    (format!("http://{address}"), handle)
}

async fn json_response(response: reqwest::Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let text = response.text().await.expect("body");
    let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, value)
}

#[tokio::test]
async fn health_ready_version_and_capabilities_answer() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let client = reqwest::Client::new();

    let (status, body) =
        json_response(client.get(format!("{base}/health")).send().await.unwrap()).await;
    assert_eq!(status, 200);
    assert_eq!(body["status"], "ok");

    let (status, body) =
        json_response(client.get(format!("{base}/ready")).send().await.unwrap()).await;
    assert_eq!(status, 200);
    assert_eq!(body["status"], "ready");

    let (status, body) =
        json_response(client.get(format!("{base}/version")).send().await.unwrap()).await;
    assert_eq!(status, 200);
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert!(body["git_sha"].is_string());

    let (status, body) = json_response(
        client
            .get(format!("{base}/capabilities"))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["store"]["kind"], "in-process");
    assert_eq!(body["chunker"]["wired"], true);
    let kinds: Vec<&str> = body["source_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|kind| kind["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"http") && kinds.contains(&"file") && kinds.contains(&"s3"));
}

#[tokio::test]
async fn the_served_openapi_is_the_committed_file_byte_for_byte() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let served = reqwest::get(format!("{base}/openapi.json"))
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let committed = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("openapi/superdocuments-serve.openapi.json"),
    )
    .expect("committed contract");
    assert_eq!(
        served.as_ref(),
        committed.as_slice(),
        "the served contract differs from the committed file"
    );
    let document: Value = serde_json::from_slice(&committed).expect("valid JSON");
    assert_eq!(document["openapi"], "3.0.3");
}

#[tokio::test]
async fn every_route_in_the_contract_is_implemented_or_named_in_capabilities() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let client = reqwest::Client::new();
    let document: Value = client
        .get(format!("{base}/openapi.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let capabilities: Value = client
        .get(format!("{base}/capabilities"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let implemented: Vec<(String, String)> = capabilities["endpoints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["method"].as_str().unwrap().to_ascii_lowercase(),
                entry["path"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let follow_ups = capabilities["follow_ups"].as_array().unwrap();
    let follow_up_text = serde_json::to_string(follow_ups).unwrap();
    for (path, item) in document["paths"].as_object().unwrap() {
        for method in item.as_object().unwrap().keys() {
            let found = implemented.iter().any(|(m, p)| m == method && p == path);
            assert!(
                found || follow_up_text.contains(path),
                "route {method} {path} is neither implemented nor listed in /capabilities"
            );
        }
    }
}

#[tokio::test]
async fn a_missing_or_wrong_key_is_refused_and_a_right_key_is_accepted() {
    let dir = scratch("auth");
    let key = format!("runtime-key-{}", std::process::id());
    let keys_file = dir.join("keys");
    std::fs::write(&keys_file, format!("# a comment\n{key}\n")).unwrap();
    let settings = Settings {
        api_keys_file: Some(keys_file),
        allow_anonymous: false,
        allowed_file_roots: vec![fixtures()],
        ..Settings::default()
    };
    let (base, _server) = spawn(state_with(settings, Arc::new(LibraryChunker))).await;
    let client = reqwest::Client::new();

    let missing = client
        .get(format!("{base}/v1/status/poll/x"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status().as_u16(), 401);
    let refusal = missing.text().await.unwrap();
    assert!(!refusal.contains(&key), "the refusal must not echo the key");

    let wrong = client
        .get(format!("{base}/v1/status/poll/x"))
        .header("X-Api-Key", "not-the-key")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status().as_u16(), 401);

    // The right key is accepted on a /v1 route...
    let right = client
        .get(format!("{base}/v1/status/poll/x"))
        .header("X-Api-Key", &key)
        .send()
        .await
        .unwrap();
    // Authenticated, so the answer is a task 404, not a 401.
    assert_eq!(right.status().as_u16(), 404);
    // ...and on the /mcp handshake, which sits behind the same layer.
    let initialize = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }
    });
    let mcp_missing = client
        .post(format!("{base}/mcp"))
        .json(&initialize)
        .send()
        .await
        .unwrap();
    assert_eq!(mcp_missing.status().as_u16(), 401, "/mcp without a key");
    let mcp_right = client
        .post(format!("{base}/mcp"))
        .header("X-Api-Key", &key)
        .json(&initialize)
        .send()
        .await
        .unwrap();
    assert_eq!(mcp_right.status().as_u16(), 200, "/mcp with the key");
    // The operational endpoints stay open.
    assert_eq!(
        client
            .get(format!("{base}/health"))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        200
    );
}

#[tokio::test]
async fn anonymous_mode_needs_the_explicit_setting() {
    let locked = Settings {
        allow_anonymous: false,
        ..Settings::default()
    };
    let (base, _server) = spawn(state_with(locked, Arc::new(LibraryChunker))).await;
    assert_eq!(
        reqwest::get(format!("{base}/v1/status/poll/x"))
            .await
            .unwrap()
            .status()
            .as_u16(),
        401
    );
}

#[tokio::test]
async fn a_file_source_stays_under_its_allowed_root() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let client = reqwest::Client::new();
    let fixture = "mixed-native-and-scanned.pdf";
    let absolute_outside = std::env::var("HOME")
        .map(|home| format!("{home}/.profile"))
        .unwrap();

    for (path, why) in [
        ("../Cargo.toml".to_string(), "a parent component"),
        (absolute_outside, "an absolute path"),
        ("/etc/passwd".to_string(), "an absolute path"),
    ] {
        let (status, body) = json_response(
            client
                .post(format!("{base}/v1/convert/source"))
                .json(&json!({ "source": { "kind": "file", "path": path } }))
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, 400, "{why} must be refused: {body}");
        assert_eq!(body["error"]["code"], "invalid_source_path", "{why}");
    }

    let inside = client
        .post(format!("{base}/v1/convert/source"))
        .json(&json!({ "source": { "kind": "file", "path": fixture }, "options": { "output": "markdown" } }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        inside.status().as_u16(),
        200,
        "{}",
        inside.text().await.unwrap()
    );
}

#[tokio::test]
async fn named_follow_up_sources_are_refused_with_their_code() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/convert/source"))
            .json(&json!({ "source": { "kind": "s3", "bucket": "b", "key": "k" } }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["code"], "source_kind_not_supported");
    assert!(body["error"]["message"].as_str().unwrap().contains("s3"));
}

#[tokio::test]
async fn a_synchronous_conversion_is_the_library_render() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let path = fixtures().join("office/basic.docx");
    let options = ConvertOptions {
        output: Output::Markdown,
        ..ConvertOptions::default()
    };
    let expected = convert_bytes_with(&options, &path, &std::fs::read(&path).unwrap())
        .expect("library render");
    let response = reqwest::Client::new()
        .post(format!("{base}/v1/convert/source"))
        .json(&json!({
            "source": { "kind": "file", "path": "office/basic.docx" },
            "options": { "output": "markdown" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(response.headers()["x-superdocuments-output"], "markdown");
    assert_eq!(response.text().await.unwrap(), expected);
}

#[tokio::test]
async fn a_multipart_upload_is_converted() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let response = upload(
        &base,
        "upload.md",
        b"# Uploaded\n\nhello from the upload\n",
        None,
    )
    .await;
    assert_eq!(response.status().as_u16(), 200);
    let text = response.text().await.unwrap();
    assert!(text.contains("hello from the upload"), "{text}");
}

/// POST one multipart upload (`file` part, optional `options` JSON part).
async fn upload(
    base: &str,
    filename: &str,
    content: &[u8],
    options: Option<&str>,
) -> reqwest::Response {
    let boundary = "X-BOUNDARY-370";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    if let Some(options) = options {
        body.extend_from_slice(
            format!(
                "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"options\"\r\n\r\n{options}"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    reqwest::Client::new()
        .post(format!("{base}/v1/convert/file"))
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn the_async_path_polls_and_serves_its_result() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let client = reqwest::Client::new();
    let accepted: Value = client
        .post(format!("{base}/v1/convert/source"))
        .json(&json!({
            "source": { "kind": "file", "path": "office/basic.docx" },
            "async": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = accepted["task_id"].as_str().expect("task id").to_string();
    let mut status = String::new();
    for _ in 0..200 {
        let poll: Value = client
            .get(format!("{base}/v1/status/poll/{id}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        status = poll["status"].as_str().unwrap().to_string();
        if status != "pending" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(status, "success");
    let result = client
        .get(format!("{base}/v1/result/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(result.status().as_u16(), 200);
    let body = result.text().await.unwrap();
    assert!(!body.is_empty());
}

#[tokio::test]
async fn single_use_results_are_served_once() {
    let settings = Settings {
        single_use_results: true,
        ..anonymous()
    };
    let (base, _server) = spawn(state_with(settings, Arc::new(LibraryChunker))).await;
    let client = reqwest::Client::new();
    let accepted: Value = client
        .post(format!("{base}/v1/convert/source"))
        .json(&json!({ "source": { "kind": "file", "path": "office/basic.docx" }, "async": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = accepted["task_id"].as_str().unwrap().to_string();
    for _ in 0..200 {
        let poll: Value = client
            .get(format!("{base}/v1/status/poll/{id}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if poll["status"] != "pending" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        client
            .get(format!("{base}/v1/result/{id}"))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        200
    );
    assert_eq!(
        client
            .get(format!("{base}/v1/result/{id}"))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        404
    );
}

#[tokio::test]
async fn batch_isolates_a_failing_request() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let body: Value = reqwest::Client::new()
        .post(format!("{base}/v1/batch"))
        .json(&json!({
            "requests": [
                { "source": { "kind": "file", "path": "office/basic.docx" } },
                { "source": { "kind": "file", "path": "does-not-exist.md" } },
                { "source": { "kind": "file", "path": "office/basic.docx" }, "async": true }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let entries = body.as_array().expect("array");
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["status"], "success");
    assert_eq!(entries[1]["status"], "error");
    assert!(entries[1]["error"]["code"].is_string());
    assert_eq!(entries[2]["status"], "accepted");
    assert!(entries[2]["task_id"].is_string());
}

#[tokio::test]
async fn the_body_cap_is_413_with_its_named_code() {
    let settings = Settings {
        max_request_body_bytes: 128,
        ..anonymous()
    };
    let (base, _server) = spawn(state_with(settings, Arc::new(LibraryChunker))).await;
    let big = "x".repeat(400);
    let response = reqwest::Client::new()
        .post(format!("{base}/v1/convert/source"))
        .json(&json!({ "source": { "kind": "file", "path": "office/basic.docx" }, "options": { "extension": big } }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 413);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "body_too_large");
}

#[tokio::test]
async fn the_page_cap_is_422_with_its_named_code() {
    let settings = Settings {
        max_pages: 1,
        ..anonymous()
    };
    let (base, _server) = spawn(state_with(settings, Arc::new(LibraryChunker))).await;
    // A generated two-page PDF (tests/common's writer).
    let pdf = common::build(&[
        common::page(None, Some("first page")),
        common::page(None, Some("second page")),
    ]);
    let response = upload(&base, "two-pages.pdf", &pdf, None).await;
    assert_eq!(response.status().as_u16(), 422);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "page_limit_exceeded");
}

#[tokio::test]
async fn the_job_cap_is_429_with_its_named_code() {
    let settings = Settings {
        max_concurrent_jobs: 1,
        ..anonymous()
    };
    let state = state_with(settings, Arc::new(LibraryChunker));
    // Hold the one slot deterministically, then ask the HTTP face for another.
    state.engine.jobs.admit("held-by-the-test").expect("admit");
    let (base, _server) = spawn(state).await;
    let response = reqwest::Client::new()
        .post(format!("{base}/v1/convert/source"))
        .json(&json!({ "source": { "kind": "file", "path": "office/basic.docx" }, "async": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 429);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "too_many_jobs");
}

#[tokio::test]
async fn the_chunk_route_is_501_until_a_chunker_is_bound() {
    let (base, _server) = spawn(state_with(
        anonymous(),
        Arc::new(superdocuments::serve::chunk::StubChunker),
    ))
    .await;
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/chunk/64"))
            .json(&json!({ "content": "# A\none two three\n" }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 501);
    assert_eq!(body["error"]["code"], "chunker_not_wired");
}

#[tokio::test]
async fn the_chunk_route_composes_over_a_bound_chunker() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/chunk/2"))
            .json(&json!({ "content": "# A\nalpha beta gamma\n", "heading_context": true }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["token_limit"], 2);
    // The heading travels with every chunk (the deepest entry of its heading
    // path), and a 2-token limit over one heading and three words splits the
    // section into several chunks - the landed chunker's charclass counter,
    // not the old reference chunker's word count.
    let chunks = body["chunks"].as_array().unwrap();
    assert!(chunks.len() > 1, "{body}");
    assert!(chunks.iter().all(|c| c["heading"] == "A"), "{body}");
    assert_eq!(chunks[0]["heading_path"][0], "A");
}

#[tokio::test]
async fn mcp_over_http_initialises_lists_tools_and_converts() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let client = reqwest::Client::new();
    let initialize: Value = client
        .post(format!("{base}/mcp"))
        .json(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(initialize["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        initialize["result"]["serverInfo"]["name"],
        "superdocuments-mcp"
    );

    let list: Value = client
        .post(format!("{base}/mcp"))
        .json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["convert", "chunk"]);

    let call: Value = client
        .post(format!("{base}/mcp"))
        .json(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "convert", "arguments": { "content": "# Hi\nbody\n", "filename": "a.md" } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(call["result"]["isError"], false);
    assert_eq!(call["result"]["content"][0]["text"], "# Hi\nbody\n");

    // A notification is answered 202 with no body.
    let notification = client
        .post(format!("{base}/mcp"))
        .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .send()
        .await
        .unwrap();
    assert_eq!(notification.status().as_u16(), 202);
}

#[tokio::test]
async fn mcp_calls_chunk_through_the_same_code() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let call: Value = reqwest::Client::new()
        .post(format!("{base}/mcp"))
        .json(&json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": { "name": "chunk", "arguments": { "content": "# H\na b c\n", "token_limit": 2 } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(call["result"]["isError"], false);
    let chunks: Value =
        serde_json::from_str(call["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(chunks["chunks"][0]["heading"], "H");
}

// ── The http source's address-class guard (item 370 review round 1) ─────

#[tokio::test]
async fn a_loopback_url_is_refused() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/convert/source"))
            .json(&json!({ "source": { "kind": "http", "url": "http://127.0.0.1:9/loop.md" } }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 400, "a loopback source must be refused: {body}");
    assert_eq!(body["error"]["code"], "source_address_refused", "{body}");
    assert!(body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("loopback"));
}

#[tokio::test]
async fn a_link_local_url_is_refused() {
    let settings = Settings {
        fetch_timeout_secs: 2,
        ..anonymous()
    };
    let (base, _server) = spawn(state_with(settings, Arc::new(LibraryChunker))).await;
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/convert/source"))
            .json(&json!({
                "source": { "kind": "http", "url": "http://169.254.169.254:9/latest/meta-data/" }
            }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 400, "a link-local source must be refused: {body}");
    assert_eq!(body["error"]["code"], "source_address_refused", "{body}");
}

#[tokio::test]
async fn a_private_address_name_is_refused_before_it_is_dialled() {
    let resolver = resolver_from(&[("private.test", vec!["10.0.0.9".parse().unwrap()], vec![])]);
    let (base, _server) = spawn(state_with_resolver(anonymous(), resolver)).await;
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/convert/source"))
            .json(&json!({ "source": { "kind": "http", "url": "http://private.test/doc.md" } }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 400, "a private-class name must be refused: {body}");
    assert_eq!(body["error"]["code"], "source_address_refused", "{body}");
}

#[tokio::test]
async fn a_redirect_to_a_private_address_is_refused_at_the_hop() {
    let mock_base = spawn_mock(Router::new().route("/start", get(start_redirect))).await;
    let port: u16 = mock_base.rsplit(':').next().unwrap().parse().unwrap();
    let resolver = resolver_from(&[
        (
            "public.test",
            vec!["203.0.113.7".parse().unwrap()],
            vec![SocketAddr::from(([127, 0, 0, 1], port))],
        ),
        ("private.test", vec!["10.0.0.9".parse().unwrap()], vec![]),
    ]);
    let (base, _server) = spawn(state_with_resolver(anonymous(), resolver)).await;
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/convert/source"))
            .json(&json!({ "source": { "kind": "http", "url": "http://public.test/start" } }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        status, 400,
        "the hop into the private class must be refused: {body}"
    );
    assert_eq!(body["error"]["code"], "source_address_refused", "{body}");
}

#[tokio::test]
async fn an_allowed_url_is_served_through_the_seam() {
    // The allowed-URL case runs through the resolver seam pointed at a local
    // mock: the name classifies as public (TEST-NET-3, outside every refused
    // class) under the DEFAULT posture, while the connection pins to the mock.
    let mock_base = spawn_mock(Router::new().route(
        "/doc.md",
        get(|| async {
            (
                [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
                "# hello from the mock source\n",
            )
        }),
    ))
    .await;
    let port: u16 = mock_base.rsplit(':').next().unwrap().parse().unwrap();
    let resolver = resolver_from(&[(
        "public.test",
        vec!["203.0.113.7".parse().unwrap()],
        vec![SocketAddr::from(([127, 0, 0, 1], port))],
    )]);
    let (base, _server) = spawn(state_with_resolver(anonymous(), resolver)).await;
    let response = reqwest::Client::new()
        .post(format!("{base}/v1/convert/source"))
        .json(&json!({
            "source": { "kind": "http", "url": "http://public.test/doc.md" },
            "options": { "output": "markdown" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let text = response.text().await.unwrap();
    assert!(text.contains("hello from the mock source"), "{text}");
}

#[tokio::test]
async fn immutable_http_source_converts_only_digest_pinned_bytes() {
    let mock_base = spawn_mock(Router::new().route(
        "/.well-known/rasl-cache/v1/synthetic-cid",
        get(|| async { "abc" }),
    )).await;
    let port: u16 = mock_base.rsplit(':').next().unwrap().parse().unwrap();
    let resolver = resolver_from(&[(
        "public.test",
        vec!["203.0.113.7".parse().unwrap()],
        vec![SocketAddr::from(([127, 0, 0, 1], port))],
    )]);
    let (base, _server) = spawn(state_with_resolver(anonymous(), resolver)).await;
    let request = |sha256: &str| json!({
        "source": { "kind": "http", "url": "http://public.test/.well-known/rasl-cache/v1/synthetic-cid",
                   "sha256": sha256, "filename": "document.md" },
        "options": { "output": "markdown" }
    });
    let client = reqwest::Client::new();
    let response = client.post(format!("{base}/v1/convert/source"))
        .json(&request("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"))
        .send().await.unwrap();
    assert_eq!(response.status().as_u16(), 200);
    assert!(response.text().await.unwrap().contains("abc"));
    let (status, body) = json_response(client.post(format!("{base}/v1/convert/source"))
        .json(&request(&"0".repeat(64))).send().await.unwrap()).await;
    assert_eq!(status, 502);
    assert_eq!(body["error"]["code"], "source_digest_mismatch");
}

#[tokio::test]
async fn the_source_size_cap_is_enforced_mid_stream() {
    // The mock streams a chunked body with no declared length; the cap (8
    // bytes) must abort the fetch while it streams, not after.
    let settings = Settings {
        max_source_bytes: 8,
        allow_private_addresses: true,
        ..anonymous()
    };
    let (base, _server) = spawn(state_with(settings, Arc::new(LibraryChunker))).await;
    let mock_base = spawn_raw_mock(chunked_response(), true).await;
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/convert/source"))
            .json(&json!({ "source": { "kind": "http", "url": format!("{mock_base}/big") } }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 413, "the streamed body must be capped: {body}");
    assert_eq!(body["error"]["code"], "body_too_large", "{body}");
}

#[tokio::test]
async fn the_fetch_timeout_is_enforced() {
    let settings = Settings {
        fetch_timeout_secs: 1,
        allow_private_addresses: true,
        ..anonymous()
    };
    let (base, _server) = spawn(state_with(settings, Arc::new(LibraryChunker))).await;
    let mock_base = spawn_raw_mock(late_response(), false).await;
    let started = Instant::now();
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/convert/source"))
            .json(&json!({ "source": { "kind": "http", "url": format!("{mock_base}/slow") } }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"]["code"], "upstream_fetch_failed", "{body}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the timeout bounded the wait"
    );
}

#[tokio::test]
async fn a_non_http_scheme_is_refused() {
    let (base, _server) = spawn(state_with(anonymous(), Arc::new(LibraryChunker))).await;
    for raw in [
        "file:///etc/passwd",
        "ftp://example.org/a.md",
        "data:text/plain,hi",
    ] {
        let (status, body) = json_response(
            reqwest::Client::new()
                .post(format!("{base}/v1/convert/source"))
                .json(&json!({ "source": { "kind": "http", "url": raw } }))
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, 400, "{raw}: {body}");
        assert_eq!(body["error"]["code"], "invalid_request", "{raw}");
    }
}

// ── The result cap, the stored budget and the batch cap ──────────────────

#[tokio::test]
async fn the_result_cap_is_422_with_its_named_code() {
    let settings = Settings {
        max_result_bytes: 8,
        ..anonymous()
    };
    let (base, _server) = spawn(state_with(settings, Arc::new(LibraryChunker))).await;
    let response = reqwest::Client::new()
        .post(format!("{base}/v1/convert/source"))
        .json(&json!({
            "source": { "kind": "file", "path": "office/basic.docx" },
            "options": { "output": "markdown" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 422);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "result_limit_exceeded");
    assert!(body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("never truncated"));
}

#[tokio::test]
async fn the_batch_cap_is_400_with_its_named_code() {
    let settings = Settings {
        max_batch_requests: 1,
        ..anonymous()
    };
    let (base, _server) = spawn(state_with(settings, Arc::new(LibraryChunker))).await;
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/batch"))
            .json(&json!({
                "requests": [
                    { "source": { "kind": "file", "path": "office/basic.docx" } },
                    { "source": { "kind": "file", "path": "office/basic.docx" } }
                ]
            }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"]["code"], "batch_limit_exceeded", "{body}");
}

#[tokio::test]
async fn a_file_source_over_the_cap_is_refused_early() {
    let dir = scratch("file-cap");
    std::fs::write(dir.join("big.md"), [b'a'; 4096]).unwrap();
    let settings = Settings {
        max_request_body_bytes: 1024,
        allowed_file_roots: vec![dir],
        ..anonymous()
    };
    let (base, _server) = spawn(state_with(settings, Arc::new(LibraryChunker))).await;
    let (status, body) = json_response(
        reqwest::Client::new()
            .post(format!("{base}/v1/convert/source"))
            .json(&json!({ "source": { "kind": "file", "path": "big.md" } }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 413, "{body}");
    assert_eq!(body["error"]["code"], "body_too_large", "{body}");
}
