#!/usr/bin/env bash
# Builds the browser version and zips it: $DIST/projectcraft-<version>-web.zip
#
# Needs trunk (cargo install trunk --locked) and the wasm32-unknown-unknown target. The zip is a
# whole static site that works from any address; hosting: packaging/web/README.md.
set -euo pipefail
# shellcheck source=../env.sh
. "$(dirname "${BASH_SOURCE[0]}")/../env.sh"

command -v trunk >/dev/null || { echo "error: trunk not found (cargo install trunk --locked)" >&2; exit 1; }
(cd "$ROOT/apps/projectcraft-web" && trunk build --release)

SITE="$ROOT/dist/web"
# Addresses from the root would break it in a folder of a site.
if grep -Eq '(src|href)="/[^/]' "$SITE/index.html"; then
  echo "error: $SITE/index.html has addresses from the root" >&2
  exit 1
fi

NAME="projectcraft-$VERSION-web"
WORK="$CARGO_TARGET_DIR/web-package"
rm -rf "${WORK:?}"
mkdir -p "$WORK/$NAME"
cp "$SITE"/*.html "$SITE"/*.css "$SITE"/*.js "$SITE"/*.wasm "$SITE"/*.png "$WORK/$NAME/"
cp "$ROOT/packaging/web/README.md" "$WORK/$NAME/HOSTING.md"
copy_docs "$WORK/$NAME"
rm -f "$DIST/$NAME.zip"
(cd "$WORK" && zip -qr9 "$DIST/$NAME.zip" "$NAME")
ls -lh "$DIST/$NAME.zip"
