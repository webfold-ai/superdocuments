#!/usr/bin/env bash
set -euo pipefail
[[ $# == 1 && "$1" == /* && ! -e "$1" && -d "$(dirname "$1")" ]] || { echo 'usage: bash install-native.sh /absolute/new-install' >&2; exit 2; }
dest=$1
cd "$(dirname "$0")"
umask 077
cargo build --locked --offline --release --features serve --bin superdocuments-serve --bin superdocuments-mcp --bin superdocuments
target=$(cargo metadata --locked --offline --format-version 1 --no-deps | python3 -c 'import json,sys;print(json.load(sys.stdin)["target_directory"])')
mkdir -m 700 "$dest"
cp "$target/release/superdocuments" "$target/release/superdocuments-serve" "$target/release/superdocuments-mcp" LICENSE SELF_HOSTING.md "$dest/"
echo "Native binaries installed. Configure owner key file; anonymous mode remains off."
