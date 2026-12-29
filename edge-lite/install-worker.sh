#!/usr/bin/env bash
set -euo pipefail
[[ $# == 1 && "$1" == /* && ! -e "$1" && -d "$(dirname "$1")" ]] || { echo 'usage: bash edge-lite/install-worker.sh /absolute/new-install' >&2; exit 2; }
dest=$1
cd "$(dirname "$0")"
umask 077
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
EDGE_BUILD_DIR="$stage" bash build.sh
mkdir -m 700 "$dest"
cp -R "$stage/worker"/. "$dest"/
cp ../LICENSE ../SELF_HOSTING.md "$dest/"
echo "Installed supplied-content Worker in $dest (disabled, no routes or secret)"
