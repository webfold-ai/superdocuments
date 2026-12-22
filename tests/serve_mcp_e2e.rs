//! The MCP server end to end: the real `superdocuments-serve` binary on a
//! real socket, driven through the MCP transport the code exposes -
//! streamable HTTP at `POST /mcp` - with a real client handshake:
//! `initialize`, `notifications/initialized`, `tools/list`, then
//! `tools/call` `convert` on a fixture file and `tools/call` `chunk` on the
//! same fixture. The chunk tool's body is compared with the HTTP route's body
//! for the same fixture (bodies, not statuses): both must be the landed
//! chunker's answer. This file is the driving script of the item 370
//! follow-up's end-to-end receipt; the same flow runs against the container
//! image on the build box and its receipts go in the PR body.

#![cfg(feature = "serve")]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

/// Kills the service when the test ends, however it ends.
struct KillOnDrop(std::process::Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-scratch/serve-mcp-e2e")
        .join(name);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// Spawn the real binary and read its listening address from stderr (the
/// settings bind `127.0.0.1:0`, so the OS picks the port and the process
/// reports it).
fn spawn_server(settings_path: &Path) -> (KillOnDrop, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_superdocuments-serve"))
        .arg("--settings")
        .arg(settings_path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn superdocuments-serve");
    let stderr = child.stderr.take().expect("stderr");
    let (sender, receiver) = channel();
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some(address) = line.split("listening on http://").nth(1) {
                let _ = sender.send(address.trim().to_string());
            }
        }
    });
    let address = receiver
        .recv_timeout(Duration::from_secs(120))
        .expect("superdocuments-serve did not report a listening address");
    (KillOnDrop(child), format!("http://{address}"))
}

async fn json_response(response: reqwest::Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let body = response.json::<Value>().await.expect("json body");
    (status, body)
}

/// The fixture: a real document with headings.
const FIXTURE: &str = "AGREEMENT.md";

#[tokio::test]
async fn the_mcp_server_answers_a_real_client_end_to_end() {
    let settings_path = scratch("handshake").join("serve.toml");
    std::fs::write(
        &settings_path,
        format!(
            "bind = \"127.0.0.1:0\"\nallow_anonymous = true\nallowed_file_roots = [\"{}\"]\n",
            fixtures().join("regression").display()
        ),
    )
    .expect("settings file");
    let (_server, base) = spawn_server(&settings_path);
    let client = reqwest::Client::new();

    // Liveness first (the image gate re-runs this flow against the container).
    let (status, health) =
        json_response(client.get(format!("{base}/health")).send().await.unwrap()).await;
    assert_eq!(status, 200, "{health}");

    // The handshake: initialize, the initialized notification, tools/list.
    let (status, initialize) = json_response(
        client
            .post(format!("{base}/mcp"))
            .json(&json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": "2025-06-18", "capabilities": {},
                            "clientInfo": { "name": "item-370-follow-up", "version": "1" } }
            }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{initialize}");
    assert_eq!(initialize["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        initialize["result"]["serverInfo"]["name"],
        "superdocuments-mcp"
    );

    let notification = client
        .post(format!("{base}/mcp"))
        .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .send()
        .await
        .unwrap();
    assert_eq!(notification.status().as_u16(), 202);

    let (status, list) = json_response(
        client
            .post(format!("{base}/mcp"))
            .json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{list}");
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["convert", "chunk"]);

    // tools/call convert on the fixture file (a `file` source under the
    // allowed root).
    let (status, converted) = json_response(
        client
            .post(format!("{base}/mcp"))
            .json(&json!({
                "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": { "name": "convert", "arguments": {
                    "source": { "kind": "file", "path": FIXTURE }, "output": "markdown" } }
            }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{converted}");
    assert_eq!(converted["result"]["isError"], false, "{converted}");
    let markdown = converted["result"]["content"][0]["text"].as_str().unwrap();
    assert!(markdown.contains("agreement"), "{markdown}");

    // tools/call chunk on the same fixture, through the landed chunker.
    let (status, chunk_call) = json_response(
        client
            .post(format!("{base}/mcp"))
            .json(&json!({
                "jsonrpc": "2.0", "id": 4, "method": "tools/call",
                "params": { "name": "chunk", "arguments": {
                    "source": { "kind": "file", "path": FIXTURE },
                    "token_limit": 96, "heading_context": true } }
            }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{chunk_call}");
    assert_eq!(chunk_call["result"]["isError"], false, "{chunk_call}");
    let mut mcp_body: Value =
        serde_json::from_str(chunk_call["result"]["content"][0]["text"].as_str().unwrap())
            .expect("the chunk tool answers its JSON body");

    // The same fixture through the HTTP route: the two bodies are equal,
    // elapsed_ms aside (the two calls are timed separately). This is the
    // binding proof - the MCP tool and the HTTP endpoint compose over one
    // chunker, and the body carries it.
    let (status, mut http_body) = json_response(
        client
            .post(format!("{base}/v1/chunk/96"))
            .json(&json!({
                "source": { "kind": "file", "path": FIXTURE },
                "heading_context": true
            }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{http_body}");
    mcp_body["elapsed_ms"] = json!(0);
    http_body["elapsed_ms"] = json!(0);
    assert_eq!(
        http_body, mcp_body,
        "the MCP chunk tool and the HTTP route must answer the same body"
    );

    // The fixture's headings travel with the chunks, and a real document
    // yields more than one.
    let chunks = http_body["chunks"].as_array().unwrap();
    assert!(
        chunks.len() > 1,
        "{} chunks for a real document",
        chunks.len()
    );
    assert!(chunks.iter().all(|c| c["heading"].as_str().is_some()));
}
