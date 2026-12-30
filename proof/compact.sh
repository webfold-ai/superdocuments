#!/usr/bin/env bash
# Run constructive extraction checks in the selected release environment.
set -euo pipefail
cd "$(dirname "$0")"
if [[ ${1:-} != --worker ]]; then
    exec "${APEIRON_HOME:?set APEIRON_HOME}/tools/cloud-proof/core" "$@" bash ./compact.sh --worker
fi
export WEBFOLD_CHARON="$JOIN_TOOLS/charon" WEBFOLD_AENEAS="$JOIN_TOOLS/aeneas" OCAMLRUNPARAM=o=40
bash ./regen.sh --check
