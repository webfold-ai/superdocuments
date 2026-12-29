# Self-host Superdocuments

There are two genuine deployment shapes, with different contracts, from this repository's source:

- **Native Rust HTTP and MCP service** (`superdocuments-serve`, `superdocuments-mcp`) for the broader documented conversion formats and routes. Existing implementation behind cargo's `serve` feature; see [SERVE.md](docs/SERVE.md). This is the right default for Office, native-text PDF, structured document output, chunking and async tasks. OCR requires the native external tools and its existing controls; never claim scanned-PDF OCR in the Worker. The service is main-source functionality; do not assume published v0.10.1 includes every main-source feature.
- **Bounded stateless Worker API** built from the same Rust text, CSV, HTML, WebVTT and iCalendar modules. No ZIP/Office/PDF/OCR/archives, filesystem, URL fetch, model, storage, preview UI or external provider. It supports actual arbitrary supplied bytes within exact supported formats and limits, not fixed examples. You operate your own account and credentials; it is not hosted auth.webfold.ai or a paid Webfold entitlement.

## Cloudflare Worker

Prerequisites: local source checkout, Rust1.97.0 with wasm32-unknown-unknown installed, Node22+ and Bash. No Cargo/third-party runtime dependency is added to the Worker. Shared CSV/table code is moved once into `src/text_documents.rs` and both native and edge use the same original implementation. Native baseline and bounded ABI parity run before packaging.

```sh
bash edge-lite/install-worker.sh /absolute/new/superdocuments-worker
cd /absolute/new/superdocuments-worker
```

Destination must be new; build runs 23 positive native-reference/WASM comparisons, 15 refusals/stale-memory controls and authenticated API fixture. The installed package has no credentials or routes, default disabled. Prior exact reviewed WASM SHA256 75e5ec1a13b4c258f38a5e5b0dc44eb5c99242fe9d411ef263f4f887e54411a0, import count0, link memory cap64MiB. Rebuild/test current source in your environment; do not silently assume the same binary hash.

Owner provision a random key, e.g. generated from `openssl rand -hex 32`, 32–128 safe base64url characters. Use the same `X-Api-Key` convention as native service, with separate independently controlled credentials. Configure `SUPERDOCUMENTS_API_KEY` as your own Worker secret and `SUPERDOCUMENTS_API_ENABLED=true` only in your selected local or authorized self-host environment. For local Wrangler testing use ignored `.dev.vars`; no secrets in Git/URLs/logs. Review [Wrangler configuration](https://developers.cloudflare.com/workers/wrangler/configuration/) and [Worker secret management](https://developers.cloudflare.com/workers/configuration/secrets/). The config starts disabled with no workers.dev or preview/public route. `npx wrangler@4.143.0 dev --local --config wrangler.toml` is a pinned historical CLI example; qualify your selected reviewed CLI. For a manual owned Cloudflare deployment, review target account/name, deploy disabled/no public route first, set secret interactively with `npx wrangler@4.143.0 secret put SUPERDOCUMENTS_API_KEY --config wrangler.toml`, qualify access, then explicitly enable your own selected route and service flag. No script deploys or provisions resources. No shared Webfold credential. Provider limits/CPU need actual workload qualification.

Worker API: GET /healthz reports limits and formats only; POST /v1/convert, raw application/octet-stream, X-Api-Key, X-Document-Format one of txt,text,md,markdown,csv,html,htm,xhtml,vtt,webvtt,ics,ical,icalendar,ifb. 64KiB raw input, 256KiB output, native memory cap64MiB; input safeguards include strict UTF-8/format profiles, CSV shape/amplification, HTML markers and calendar/cue admission. Success returns Markdown bytes as inert attachment and exact SHA256 header. All other paths (including prior UI), URL query, compressed envelope and unimplemented formats refused. No cookies or bearer fallback, no content logging or storage. Keep user-owned ingress quotas/rate limits and use only own authorized documents. Use provided key securely:

```sh
printf 'header = "X-Api-Key: %s"\n' "$SUPERDOCUMENTS_API_KEY" |   curl --config - -fsS -X POST http://127.0.0.1:8787/v1/convert   -H 'Content-Type: application/octet-stream' -H 'X-Document-Format: csv'   --data-binary @your-table.csv -o document.md
```

## Native local install, CLI, Docker, Kubernetes

Build the already implemented Rust service and CLI from this source; do not use the Worker profile for broader formats. Prepare your authorized Cargo dependency cache first (pinned lock, no credentials in source); the installer is offline and creates a new destination only after building. If cache is missing, review/prefetch dependencies in your own environment and retry.

```sh
bash install-native.sh /absolute/new/superdocuments
# configure your own private key file and settings, then
/absolute/new/superdocuments/superdocuments-serve --settings /absolute/your/settings.toml
```

Settings example for upload-only local qualification:

```toml
bind = "127.0.0.1:8080"
api_keys_file = "/absolute/your/private/key-file"
allow_anonymous = false
allowed_file_roots = []
allow_private_addresses = false
max_redirect_hops = 0
max_request_body_bytes = 131072
single_use_results = true
```

Use a private one-key-per-line file, never anonymous for deployed use. Native routes: /health, /ready, /version, /capabilities and /openapi.json; authenticated POST /v1/convert/file multipart, /v1/convert/source and others documented in [SERVE.md](docs/SERVE.md). Native supports source URLs when enabled by its existing guard; for upload-only deployment deny egress at the host/network layer, not merely by choosing upload route. Tasks/results are process-local and any valid key currently can read other results; **one trusted operator/tenant per instance**, do not share keys across mutually untrusted users, use one replica until a separate durable scoped job store is qualified. No restart-safe async claims.

```sh
printf 'header = "X-Api-Key: %s"\n' "$SUPERDOCUMENTS_NATIVE_KEY" |   curl --config - -fsS -X POST http://127.0.0.1:8080/v1/convert/file   -F file=@your-document.docx -F output=markdown -o document.md
```

CLI: `superdocuments convert FILE`. Local MCP: `superdocuments-mcp` stdio, current routes/features from executable. Native Dockerfile is already in root, uses pinned runtime base and nonroot user10001. Build release binaries with `cargo build --locked --offline --release --features serve --bin superdocuments-serve --bin superdocuments-mcp`, create dist and copy exact binaries per Dockerfile, then `docker build -t superdocuments-serve:local .`. Mount your own settings/key file read-only and readable by container UID10001, set SUPERDOCUMENTS_SERVE_SETTINGS to mounted path, publish loopback only. Never copy the documented anonymous development smoke into an exposed service. `deploy/k8s-selfhost.yaml` is a reviewed starting template for the actual native container: replace image with independently verified digest, create owner Secret `superdocuments-api-keys` with key `keys` (from private file), review namespace/network policy, one replica, no public ingress, egress denied. Check CNI enforcement and capacity before operator apply. No Docker/K8s execution or registry publication by source author.

## Qualification

Actual retained native text core source: 23 native-reference/WASM exact positives, 15 negative controls plus stale buffers/import-free/memory guard. New authenticated API source executed against exact native Wasm in Node24.24.0: **24/24** controls, **6 exact byte parity** cases txt/md/csv/html/vtt/ics. API is a Worker module, not a complete native server. Author tests ran exact source using local import-path substitutions only because workspace was read-only. No public deployment.

Full native server integration test is explicit: launch own loopback native server with body cap131072 and configured key, and independently start your local Worker with owner key. From repo root set SUPERDOCUMENTS_NATIVE_ORIGIN=http://127.0.0.1:8080, SUPERDOCUMENTS_WORKER_ORIGIN=http://127.0.0.1:8787, SUPERDOCUMENTS_NATIVE_KEY and SUPERDOCUMENTS_WORKER_KEY privately, run `node edge-lite/tests/serve-parity.mjs`. It exercises actual multipart native and raw Worker on same CSV with byte parity, actual native DOCX vs Worker refusal, auth missing/wrong and size controls. Fresh full native build, actual native HTTP vs Workerd test and Docker/K8s remain unexecuted by this source author (no writable executor and no retained native serve executable). No claim those passed or broad Worker PDF/OCR support.
