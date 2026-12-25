#!/usr/bin/env bash
# Run by trunk after a build (Trunk.toml). Trunk writes the script that starts the program into the
# page; this moves it to a file of its own, so that the page's security policy allows no inline script.
set -euo pipefail
cd "$TRUNK_STAGING_DIR"
# Named by the program it starts, as browsers may keep it for good.
main=$(basename projectcraft-web-*_bg.wasm _bg.wasm)
own="start-${main#projectcraft-web-}.js"
awk -v own="$own" '
  /^<script type="module">$/ && !done { inside = 1; done = 1; print "<script type=\"module\" src=\"./" own "\"></script>"; next }
  inside && /^<\/script>$/ { inside = 0; next }
  inside { print > own; next }
  { print }
' index.html >index.new
mv index.new index.html
if [[ ! -s "$own" ]] || grep -q '<script[^>]*>[^<]' index.html || grep -qx '<script type="module">' index.html; then
  echo "error: trunk writes the page another way now; look at own-script.sh" >&2
  exit 1
fi
