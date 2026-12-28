#!/bin/sh
# Explicit, optional acquisition of upstream research reference assets.
# Do not redistribute weights. Review separate upstream rights before shipping.
# No model is loaded or downloaded by cargo test.
set -eu
if [ "$#" != 1 ]; then echo "usage: sh scripts/fetch-models.sh OUTPUT_DIR" >&2; exit 2; fi
mkdir -p "$1"; cd "$1"
mkdir -p ben glyphly guj
fetch() {
  url=$1; path=$2; expected=$3; cap=$4
  if [ ! -f "$path" ] || ! printf '%s  %s\n' "$expected" "$path" | sha256sum -c - >/dev/null; then
    curl --fail --location --silent --show-error --connect-timeout 15 --max-time 180 --max-filesize "$cap" "$url" -o "$path.partial"
    printf '%s  %s\n' "$expected" "$path.partial" | sha256sum -c -
    mv "$path.partial" "$path"
  fi
  printf '%s  %s\n' "$expected" "$path" | sha256sum -c -
}
hf=https://huggingface.co/muhib-karim/shobdo/resolve/084de356f201a646821fb96f74880d0cf1964e3e
fetch "$hf/shobdo-read-rec-int8.onnx" ben/shobdo-read-rec-int8.onnx 79b642540b5da74a0ac39317363162976df8af7785beb37677c0ebf6fdab5457 5000000
fetch "$hf/shobdo-read-meta.json" ben/shobdo-read-meta.json 6190edcddd4155180e3b81731b852613d85da16e53eebe8f7208a6d73a2a1ff6 10000
g=https://github.com/JordanManoj/glyphly/releases/download/models-v2
fetch "$g/bengali_lines_v1.onnx" glyphly/bengali_lines_v1.onnx 843716befc08ac94d42567f349dfdb17d63b9c60f98da1753c65d37510ade608 15000000
fetch "$g/punjabi_lines_v2.onnx" glyphly/punjabi_lines_v2.onnx de0f824de1f2b9aa3c1d67978b960615e6f47d46c749a5e97cb888fdce724b1b 15000000
fetch "$g/gujarati_lines_v1.onnx" glyphly/gujarati_lines_v1.onnx 829e7057df24c7f96d493bd4a383df998ebc0029ee1706bf0799bab535445376 15000000
fetch "$g/odia_parseq_int8.onnx" glyphly/odia_parseq_int8.onnx 3079e88d2f4e1b2589ccf71820b0bea4c2f051c5ca1b4e3194f903fa4985d799 35000000
p=https://huggingface.co/ftaxats/gujarati-ocr-svtr/resolve/6202d148fa36e87739d7d85c4b6804f65c5a4a0c
fetch "$p/inference.pdiparams" guj/inference.pdiparams 5372a0609559497adb24b2f5eef3f356c3077c7fab33034eec5b2b6b8a8ee4f7 10000000
fetch "$p/inference.json" guj/inference.json 4efd3eb0dc002eff604249f52a0b9b3f537693484157a6143d45bd472b6d1eee 200000
fetch "$p/inference.yml" guj/inference.yml a1232590a545ce9abe6f14f8521186a04078a1f1d20ff2ea4c9b3dcedc95646d 20000
fetch "$p/gu_dict.txt" guj/gu_dict.txt 8f39c0d2bcfe496c2ec07cf0af00b37e7b3c14fcd6d480430ca17ae23818de89 10000
