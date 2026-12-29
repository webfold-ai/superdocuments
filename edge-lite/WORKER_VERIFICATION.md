# Authenticated text Worker verification

Exact public source checkpoint 45a8bcdc8e09b93dffa4ba72d5f9967fb78f9cf8, API blob 996185d188ff8363a2dc3f2cd5522ead96305b35, Worker blob 3279586e80ee3b3c0f0f932ea00d6df7c68918b4, retained native import-free WASM SHA256 75e5ec1a13b4c258f38a5e5b0dc44eb5c99242fe9d411ef263f4f887e54411a0.

Independent local Workerd/Miniflare 5.20261217.1 qualification actually executed the authenticated Worker: **22/22 HTTP assertions and 6/6 exact direct native output byte parity** on supplied text, Markdown, CSV, HTML, VTT and ICS. Wrong/missing key, malformed input, oversize and explicitly unsupported DOCX/PDF refused. Separate author Node24.24.0 actual WASM fixture passed 24/24 and 6/6 after source reconstruction. No public deployment, provider call, storage or billing. This qualifies the bounded text-v1 Worker, not full native Office server, fresh Rust build in a new checkout, Docker/K8s, OCR or hosted Webfold auth.

Portable actual fixture: `EDGE_BUILD_DIR=/absolute/checked/native-build MINIFLARE_MODULE=/absolute/approved/miniflare/module node edge-lite/tests/workerd-api.mjs`. Use exact retained WASM/Worker source, local synthetic key only, no external account. Native HTTP vs Worker multipart parity remains separately staged in `tests/serve-parity.mjs`.
