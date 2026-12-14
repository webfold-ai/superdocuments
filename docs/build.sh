#!/bin/sh
# The static docs build: no network, no package manager, no framework.
#
#   docs/build.sh            write docs/dist
#
# Cloudflare Pages runs this with the repository root as the root directory and
# docs/dist as the output directory (see docs/wrangler.toml). The config builder
# is copied as-is; the Markdown docs are copied beside it for the Pages site.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
out="$root/dist"

rm -rf "$out"
mkdir -p "$out/docs"

# The browser-only config builder is the site's index.
cp -R "$root/builder/." "$out/"
rm -f "$out/app.test.mjs"

# The Markdown reference docs ship beside it, unchanged.
for file in "$root"/*.md; do
  [ -e "$file" ] || continue
  cp "$file" "$out/docs/"
done

printf 'built %s: %s files\n' "$out" "$(find "$out" -type f | wc -l)"
