#!/bin/sh
# Explicitly run benchmark executables against already-admitted model and raster
# files. No network access; raw predictions only to local receipt directory.
set -eu
if [ "$#" != 3 ]; then echo "usage: sh scripts/run.sh BIN_DIR DATA_DIR OUTPUT_DIR" >&2; exit 2; fi
bin=$(realpath "$1"); data=$(realpath "$2"); mkdir -p "$3"; out=$(realpath "$3")
cd "$data"
run() {
  name=$1; mode=$2; model=$3; meta=$4; manifest=$5
  "$bin/indic-reference" "$mode" "$model" "$meta" "$manifest" > "$out/$name.log" 2> "$out/$name.stderr.log" || { tail -20 "$out/$name.stderr.log" >&2; exit 1; }
  tail -2 "$out/$name.log"
}
run bengali-shobdo bengali ben/shobdo-read-rec-int8.onnx ben/shobdo-read-meta.json corpus/bengali-manifest.tsv
run bengali-glyphly bengali-glyphly glyphly/bengali_lines_v1.onnx - corpus/bengali-manifest.tsv
run gujarati gujarati glyphly/gujarati_lines_v1.onnx - corpus/gujarati-manifest.tsv
run punjabi punjabi glyphly/punjabi_lines_v2.onnx - corpus/punjabi-manifest.tsv
run odia-word odia glyphly/odia_parseq_int8.onnx - corpus/odia-word-manifest.tsv
run odia-line odia-line glyphly/odia_parseq_int8.onnx - corpus/odia-manifest.tsv
"$bin/paddle-gujarati-stem" > "$out/paddle-gujarati-stem.log" 2>&1
tail -1 "$out/paddle-gujarati-stem.log"
