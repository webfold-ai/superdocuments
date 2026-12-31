# Serving superdocuments: the HTTP API and MCP server

`superdocuments-serve` is the HTTP conversion service and `superdocuments-mcp`
is its stdio MCP face. Both are in this repository, behind the `serve` cargo
feature, and both call the same conversion module. There is no Python, no model
weights and no second renderer: every conversion is the library's own render.

This page is the operator checklist: every setting, its default, the caps and
the error each refusal returns, the auth model, the image's run line and the
follow-ups.

## Quick start

```sh
# a settings file (all keys optional)
cat > superdocuments-serve.toml <<'EOF'
bind = "127.0.0.1:8080"
api_keys_file = "/etc/superdocuments/keys"
allowed_file_roots = ["/srv/documents"]
EOF

# one key per line
printf '%s\n' "$(openssl rand -hex 32)" > /etc/superdocuments/keys

cargo run --features serve --bin superdocuments-serve
curl -sS http://127.0.0.1:8080/health
```

`--allow-anonymous` (or `allow_anonymous = true`) serves without a key. It is for
a local laptop **only**; a deployed service must have keys and must not set it.

## Settings

The service reads one flat settings file, then a few environment overrides.
Format: one `key = value` per line, `#` starts a comment, values are quoted
strings, integers, booleans, or a bracketed list of quoted strings. An unknown
key is a start-up error, never silently ignored.

Resolution order for the file:

1. `--settings FILE` on the command line,
2. `$SUPERDOCUMENTS_SERVE_SETTINGS`,
3. `./superdocuments-serve.toml` (optional),
4. built-in defaults.

| Setting | Default | Meaning |
| --- | --- | --- |
| `bind` | `127.0.0.1:8080` | Listening address. In a container use `0.0.0.0:8080`. |
| `api_keys_file` | none | One API key per line; `#` comments and blank lines ignored. A key is never logged or echoed. |
| `allow_anonymous` | `false` | Serve without `X-Api-Key`. Local laptop only. |
| `allowed_file_roots` | `[]` | Directories a `file` source may read under. Empty means file sources are disabled. |
| `sync_wait_secs` | `120` | How long a synchronous request waits before it answers `202` with a task id. |
| `max_request_body_bytes` | `52428800` (50 MiB) | Request body cap, and the cap on a document's bytes. |
| `max_pages` | `500` | Page cap for PDF inputs (`0` disables it). |
| `max_concurrent_jobs` | `4` | Running background conversions; `0` refuses every job. |
| `job_ttl_secs` | `3600` | How long a job (running or finished) is kept. |
| `max_jobs_stored` | `128` | Job store size cap; the oldest finished job is evicted first. |
| `single_use_results` | `false` | A result is served once, then it is gone (`404`). |
| `fetch_timeout_secs` | `60` | Timeout for an `http` source, per hop. |
| `max_source_bytes` | `52428800` (50 MiB) | Size cap for an `http` source, enforced while the body streams. |
| `allow_private_addresses` | `false` | Whether the `http` source may fetch loopback, private (RFC 1918), link-local and their IPv6 forms. Default refuses them on every hop, including redirect targets; unspecified and multicast are refused regardless. |
| `max_redirect_hops` | `5` | Redirect hops an `http` source may follow; every hop is re-resolved and re-classified before it is followed. `0` follows none. |
| `max_result_bytes` | `67108864` (64 MiB) | Render size cap (`0` disables it). A result over the cap is refused with `result_limit_exceeded` (422), never truncated. |
| `max_stored_result_bytes` | `536870912` (512 MiB) | The stored-results budget in bytes, counted on the bytes actually stored; the store evicts its oldest finished results under it, and `0` stores nothing. |
| `max_batch_requests` | `8` | Requests one `/v1/batch` call may carry (`batch_limit_exceeded` beyond it). |
| `chunk_token_limit` | `512` | Default token limit when the route does not name one. |
| `chunk_heading_context` | `true` | Whether chunks carry their heading by default. |

Environment overrides (after the file): `SUPERDOCUMENTS_SERVE_SETTINGS`,
`SUPERDOCUMENTS_SERVE_BIND`, `SUPERDOCUMENTS_API_KEYS_FILE`,
`SUPERDOCUMENTS_ALLOW_ANONYMOUS`, `SUPERDOCUMENTS_ALLOWED_FILE_ROOTS`
(colon-separated paths).

## Caps and the error each refusal returns

Every refusal is a JSON body `{"error": {"code": "...", "message": "..."}}`.
A client branches on `code`, never on the prose.

| Cap | Refusal | Status |
| --- | --- | --- |
| `max_request_body_bytes` | `body_too_large` | 413 |
| `max_pages` (PDF) | `page_limit_exceeded` | 422 |
| `max_concurrent_jobs` | `too_many_jobs` | 429 |
| `max_source_bytes` (http source) | `body_too_large` | 413 |
| `max_jobs_stored` (all slots running) | `too_many_jobs` | 429 |
| address class (http source: loopback, private, link-local, unspecified, multicast, and their IPv6 forms) | `source_address_refused` | 400 |
| `max_redirect_hops` (http source) | `too_many_redirects` | 502 |
| `max_result_bytes` (a render) | `result_limit_exceeded` | 422 |
| `max_stored_result_bytes` (nothing evictable left) | `store_budget_exhausted` | 507 |
| `max_batch_requests` | `batch_limit_exceeded` | 400 |

Other named codes: `unauthorized` (401), `invalid_request` (400),
`invalid_source_path` (400, a `..` component, an absolute path or a path
outside every allowed root), `file_source_disabled` (400, no allowed root),
`source_read_failed` (400), `source_kind_not_supported` (400, an s3/gcs/
azure_blob/google_drive request), `upstream_fetch_failed` (502),
`conversion_failed` (422), `task_not_found` (404), `task_not_ready` (409),
`chunker_not_wired` (501), `token_limit_invalid` (422), `internal_error` (500).

The stored-results budget is the real memory bound of the async store: at the
defaults at most 512 MiB of stored results (a single result over
`max_result_bytes`, 64 MiB, is refused outright), plus the in-flight
conversions themselves. When a finished result would push the store past the
budget, the oldest finished results are evicted first; when nothing evictable
remains, new jobs are refused with `store_budget_exhausted` (507).

## Auth model

- Every `/v1` route and `/mcp` requires `X-Api-Key`.
- Keys come from `api_keys_file` (env `SUPERDOCUMENTS_API_KEYS_FILE` wins over
  the setting). No keys configured means every protected request is `401`.
- Keys are compared in constant time and are never logged, never echoed in an
  error, and never returned by `/capabilities` (it reports only how many are
  configured).
- Tasks and results are **not** scoped to the creating key: any valid key can
  poll or take any task id. Do not hand out more than one key unless every
  holder may read every result.
- `/health`, `/ready`, `/version`, `/capabilities` and `/openapi.json` are open.
- Anonymous mode exists only behind an explicit `allow_anonymous = true`.

## Routes

| Route | What it does |
| --- | --- |
| `GET /health` | Liveness; checks no dependency. |
| `GET /ready` | The conversion engine is initialised. |
| `GET /version` | Crate version and the git revision recorded at build time. |
| `GET /capabilities` | Source kinds (wired and follow-up), formats, caps, chunker state, store kind. |
| `GET /openapi.json` | The OpenAPI contract, byte for byte the committed file. |
| `POST /v1/convert/source` | Convert a source (`http`, `file`). Sync by default, `async: true` for a task id. |
| `POST /v1/convert/file` | Multipart upload (`file`, optional `options` JSON and `output`). |
| `GET /v1/status/poll/{id}` | A task's state: `pending`, `success`, `failure`. |
| `GET /v1/result/{id}` | A finished task's result, in the same body as the sync route. |
| `POST /v1/batch` | An array of conversion requests (at most `max_batch_requests`); each is answered on its own (result, task id or error). |
| `POST /v1/chunk/{token_limit}` | Convert to Markdown and split into chunks with heading context. |
| `POST /mcp` | MCP streamable HTTP (JSON-RPC 2.0) with the `convert` and `chunk` tools. |

The response body of a synchronous conversion is the render itself: `text/markdown`
for Markdown, `application/json` for the DoclingDocument JSON, `text/plain` for
Doctags. Metadata is in `X-Superdocuments-Output`, `-Filename`, `-Source-Kind`
and `-Elapsed-Ms`.

The async store is **in-process**: a bounded map with a TTL, a size cap and a
stored-results budget. Redis is not part of this build; a multi-replica
deployment would need a shared store (a follow-up).

## Chunking

`POST /v1/chunk/{token_limit}` and the MCP `chunk` tool are defined over a
`Chunker` trait and compose through one request path. The production binding
is the library's heading-aware chunker (Orca item 369): the conversion path
renders the source to Markdown, the chunker parses it into the typed document
and chunks it, and the DocChunk meta maps onto the route's shape (`heading`
is the deepest heading, `heading_path` the path from the top-level section
down to it). There is no second chunk implementation in the service; a build
without the `docling` feature keeps a stub that answers `501
chunker_not_wired`, and `/capabilities` reports `chunker.wired` either way.
Tests: `tests/serve_mcp_e2e.rs` spawns the real service binary and proves the
MCP tool's chunk body equals the HTTP route's body for a real fixture with
headings.

## The MCP server

- Streamable HTTP at `POST /mcp` on the same port, behind the same `X-Api-Key`
  and the same JSON-RPC 2.0 envelope (a notification is answered `202` with no
  body).
- stdio: `superdocuments-mcp` reads newline-delimited JSON-RPC from stdin and
  writes one response line per request to stdout (the local face; the same
  `dispatch`, so the same tools and schemas).
- Tools: `convert` (source or uploaded document to a chosen output format;
  `markdown`, `docling-json` or `doctags`) and `chunk` (document to
  token-limited chunks with heading context). The input schemas are the tool
  list `tools/list` returns (the same shapes the OpenAPI document gives the
  HTTP equivalents: `source`/`content`, `filename`, the output enum and,
  for `chunk`, `token_limit` and `heading_context`).
- Protocol: the current revision is `2026-07-28` (stateless discovery through
  `server/discover`); the earlier `initialize` handshake is also answered so
  existing clients work.
- End to end: `tests/serve_mcp_e2e.rs` drives a real handshake against the
  real binary (initialize, tools/list, tools/call `convert` on a fixture file,
  tools/call `chunk` on the same) and compares the chunk body with the HTTP
  route's for the same fixture.

## The container image

The Dockerfile at the repository root is multi-stage: a builder stage stages
the release binaries (no stripping and no toolchain in the image), and a
`debian:trixie-slim` runtime stage - pinned by digest, with the
`org.opencontainers.image` labels (source, revision, licenses) - runs them as
a non-root user. Build the binaries first (the dependency graph includes
private git dependencies, so the cargo build happens where the git credentials
are, on the build box):

```sh
cargo build --release --features serve --bin superdocuments-serve --bin superdocuments-mcp
docker build -t superdocuments-serve:local .
docker run --rm -d -p 127.0.0.1:8080:8080 \
  -v /srv/documents:/srv/documents:ro \
  -e SUPERDOCUMENTS_ALLOW_ANONYMOUS=true \
  superdocuments-serve:local
curl -sS http://127.0.0.1:8080/health
docker rm -f <container>
docker rmi superdocuments-serve:local
```

The image entrypoint binds `0.0.0.0:8080`; mount a settings file and a key file
for anything but a local smoke test, and never run the image with anonymous
access.

## Production checklist

1. Keys: create `api_keys_file`, keep it `0600`, and leave `allow_anonymous` off.
2. Bind: `0.0.0.0:8080` inside the container, published to `127.0.0.1` or behind
   the gateway.
3. Caps: size `max_request_body_bytes`, `max_pages` and `max_concurrent_jobs`
   for the host's memory; the defaults are conservative.
4. Store: keep one replica until a shared job store exists; results live in the
   process and vanish on restart.
5. Single-use: turn on `single_use_results` when results may carry sensitive
   document text.
6. File sources: add only the roots you mean, read-only; no root means file
   sources are off.
7. HTTP sources: the `http` source is an SSRF surface. By default the service
   resolves the URL's host and refuses loopback, RFC 1918 private, link-local
   (the cloud-metadata class), unspecified, the whole this-network block
   (`0.0.0.0/8`), multicast, and the carrier-grade NAT shared range
   (`100.64.0.0/10`) - plus the IPv6 forms (loopback, unique-local,
   link-local, and the IPv4-mapped, IPv4-compatible and NAT64 embeddings,
   each classified as its embedded IPv4 address) - and it re-resolves and
   re-classifies every redirect hop under `max_redirect_hops`, so a redirect
   cannot bypass the guard. The connection is pinned to the addresses the
   guard classified, so DNS cannot answer differently between the check and
   the fetch.
   `allow_private_addresses = true` is the explicit opt-out for a self-hosted
   deployment that needs internal sources. Its semantics are the private
   classes as a whole and nothing else: loopback, RFC 1918, link-local and
   unique-local - the same list as before the this-network, carrier-grade-NAT
   and embedding additions. The additions deliberately stay outside it: no
   HTTP target is ever a this-network address (same reasoning as
   unspecified), carrier-grade NAT is shared transit space rather than
   self-hosted infra, and the embeddings are not classes of their own - they
   take their embedded literal's class, so the setting governs them exactly as
   it governs the plain and IPv4-mapped forms of the same literal. Unspecified
   and multicast stay refused even with the setting. Keep the setting off
   unless the deployment needs it.
8. Chunker: check `/capabilities` -> `chunker.wired` before relying on
   `/v1/chunk`.
9. Health: probe `/health` for liveness and `/ready` for readiness.
10. Image: pin the tag your deployment applies; a lane builds and smokes locally
   and pushes nothing.

## Follow-ups

- `s3`, `gcs`, `azure_blob` and `google_drive` sources (named in
  `/capabilities`; requests are refused with `source_kind_not_supported`).
- A Redis-backed job store for multiple replicas.
- The five extra renders from item 369 in the output list, once merged.

### Immutable HTTP / RASL sources

The existing HTTP source accepts an optional `sha256` (64 lowercase hex digits)
and, when pinned, an optional single `filename` for conversion of CID URLs.
Supply the digest from a trusted manifest, independent of the remote response.
For example: `{"kind":"http","url":"https://public.example/.well-known/rasl-cache/v1/<cid>","sha256":"<64 lower hex digits>","filename":"report.pdf"}`.
The existing per-hop SSRF guard, size caps and timeout still apply. A mismatch
returns `502 source_digest_mismatch` without sending bytes to the parser.
No private or revocable source is published or cached by this option. Gateway
cache eligibility is a separate operator policy.

### Pinned Lorelake dataset source

An operator can configure one trusted dataset repository for a dedicated
conversion deployment using `SUPERDOCUMENTS_DATASET_ORIGIN`,
`SUPERDOCUMENTS_DATASET_REPO` (namespace/name), and
`SUPERDOCUMENTS_DATASET_TOKEN`. All callers permitted to convert on that
deployment can read the configured dataset: do not use a broad shared
credential across tenants. The existing address class policy still applies;
private native addresses require the separate operator opt-in. The source
refuses redirects, mutable aliases and mismatched file bytes.

```json
{"source":{"kind":"dataset","revision":"<64 lowercase SHA-256 hex>","path":"doc.md","sha256":"<expected file SHA-256>"},"options":{"output":"markdown"}}
```

The token is never accepted from conversion request bodies or passed to other
origins. No extra document storage is created. Reproduce a live native test
with `python tests/lorelake_roundtrip.py <iotadb-server> <superdocuments-serve>`
and `huggingface_hub==1.26.0`. Uses synthetic markdown and verifies wrong digest
and mutable revision rejection.
