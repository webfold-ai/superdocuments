#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
OUT=${EDGE_BUILD_DIR:-"$PWD/out"}
mkdir -p "$OUT"
rustc +1.97.0 --edition 2021 --crate-name superdocuments_edge_lite --crate-type rlib -C opt-level=2 src/lib.rs -o "$OUT/libsuperdocuments_edge_lite.rlib"
rustc +1.97.0 --edition 2021 -C opt-level=2 -C strip=symbols src/main.rs --extern superdocuments_edge_lite="$OUT/libsuperdocuments_edge_lite.rlib" -o "$OUT/edge-native"
rustc +1.97.0 --edition 2021 -C opt-level=2 -C strip=symbols tests/native-reference.rs -o "$OUT/native-reference"
rustc +1.97.0 --edition 2021 --crate-name superdocuments_edge_lite --crate-type cdylib --target wasm32-unknown-unknown -C opt-level=z -C panic=abort -C lto=yes -C strip=symbols -C link-arg=--max-memory=67108864 src/lib.rs -o "$OUT/superdocuments_edge.wasm"
EDGE_BUILD_DIR="$OUT" node tests/parity.mjs
EDGE_BUILD_DIR="$OUT" node tests/authenticated-api.mjs
mkdir -p "$OUT/worker"
cp worker/{api.mjs,worker.mjs,wrangler.toml,.gitignore} "$OUT/worker/"
cp "$OUT/superdocuments_edge.wasm" "$OUT/worker/"
(cd "$OUT" && sha256sum edge-native native-reference superdocuments_edge.wasm worker/*.mjs worker/wrangler.toml)
