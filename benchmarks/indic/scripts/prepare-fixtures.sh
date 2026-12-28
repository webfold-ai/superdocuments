#!/bin/sh
# Text-only fixture generator. Caller supplies repository-native Ruler/Framefold
# renderer and writes to a separate scratch directory. Never downloads fonts.
set -eu
if [ "$#" != 2 ]; then echo "usage: sh scripts/prepare-fixtures.sh NATIVE_RENDERER OUTPUT_DIR" >&2; exit 2; fi
renderer=$(realpath "$1"); test -x "$renderer"
mkdir -p "$2"; out=$(realpath "$2"); cd "$out"
fontdir=${FONT_DIR:-/usr/share/fonts/truetype/noto}
mkdir -p corpus
cat > corpus/bengali.txt <<'EOF'
আজ আকাশ পরিষ্কার এবং বাতাস শান্ত।
বিদ্যালয়ে ছাত্ররা নতুন বই পড়ছে।
চিঠিতে লেখা আছে ১২৩ টাকা।
EOF
cat > corpus/gujarati.txt <<'EOF'
આજે આકાશ સ્વચ્છ છે અને પવન શાંત છે.
વિદ્યાર્થીઓ શાળામાં નવું પુસ્તક વાંચે છે.
ચિઠ્ઠીમાં ૧૨૩ રૂપિયા લખ્યા છે.
EOF
cat > corpus/punjabi.txt <<'EOF'
ਅੱਜ ਅਸਮਾਨ ਸਾਫ਼ ਹੈ ਅਤੇ ਹਵਾ ਸ਼ਾਂਤ ਹੈ।
ਵਿਦਿਆਰਥੀ ਸਕੂਲ ਵਿੱਚ ਨਵੀਂ ਕਿਤਾਬ ਪੜ੍ਹਦੇ ਹਨ।
ਚਿੱਠੀ ਵਿੱਚ ੧੨੩ ਰੁਪਏ ਲਿਖੇ ਹਨ।
EOF
cat > corpus/odia.txt <<'EOF'
ଆଜି ଆକାଶ ସଫା ଏବଂ ପବନ ଶାନ୍ତ ଅଛି।
ଛାତ୍ରମାନେ ବିଦ୍ୟାଳୟରେ ନୂଆ ପୁସ୍ତକ ପଢ଼ନ୍ତି।
ଚିଠିରେ ୧୨୩ ଟଙ୍କା ଲେଖା ଅଛି।
EOF
: > corpus/fonts.sha256
for pair in 'bengali Bengali' 'gujarati Gujarati' 'punjabi Gurmukhi' 'odia Oriya'; do
 set -- $pair; l=$1; script=$2; mkdir -p "corpus/$l"
 : > "corpus/$l-manifest.tsv"; : > "corpus/$l-word-manifest.tsv"
 count=0
 for family in Sans Serif; do for style in Regular Bold; do
  font="$fontdir/Noto$family$script-$style.ttf"
  if [ "$l" = odia ] && [ "$family" = Serif ]; then continue; fi
  test -f "$font" || { echo "Missing required fixture font $font" >&2; exit 1; }
  count=$((count+1))
  sha256sum "$font" >> corpus/fonts.sha256
  name=$(basename "$font" .ttf); n=0
  while IFS= read -r line; do
   n=$((n+1)); file="$out/corpus/$l/$name-$n.pgm"
   "$renderer" shaped-raster "$font" 0 42 "$line" "$file"
   printf '%s\t%s\n' "$file" "$line" >> "corpus/$l-manifest.tsv"
   if [ "$l" = odia ]; then m=0; for word in $line; do
    m=$((m+1)); file="$out/corpus/$l/$name-$n-word$m.pgm"
    "$renderer" shaped-raster "$font" 0 42 "$word" "$file"
    printf '%s\t%s\n' "$file" "$word" >> "corpus/$l-word-manifest.tsv"
   done; fi
  done < "corpus/$l.txt"
 done; done
 test "$count" -gt 0
done
sha256sum corpus/*/*.pgm > corpus/fixtures.sha256
wc -l corpus/*manifest.tsv
