#!/usr/bin/env bash
# Signs a release's SHA256SUMS.txt with the release key: writes SHA256SUMS.txt.sig beside it, an ed25519
# signature in base64. A copy of ProjectCraft installs an update only when it holds (docs/releasing.md).
#
#   PROJECTCRAFT_RELEASE_KEY=... packaging/sign-sums.sh <folder>
#
# The key (base64 PKCS#8, as `cargo xtask release-key new` writes it) comes by the environment and is never
# printed nor written to a file. The runner's own OpenSSL signs: the job that has the key runs nothing built
# from this repository. The signature is checked with the public key that the program itself carries, or
# RELEASE_PUBLIC_KEY in a test.
set -euo pipefail

sums="$1/SHA256SUMS.txt"
root="$(cd "$(dirname "$0")/.." && pwd)"
fail() { echo "::error::$1"; exit 1; }
unhex() { local hex; hex="$(cat)"; printf '%b' "$(sed 's/../\\x&/g' <<<"$hex")"; }

public="${RELEASE_PUBLIC_KEY:-$(sed -n 's/^pub const RELEASE_KEYS: \[&str; 2\] = \["\([^"]*\)".*/\1/p' "$root/crates/net/src/download.rs")}"
public="$(base64 -d <<<"$public" | od -An -v -tx1 | tr -d ' \n')"
[ "${#public}" = 64 ] || fail "there is no public release key in crates/net/src/download.rs"
key="$(printf '%s' "${PROJECTCRAFT_RELEASE_KEY:-}" | tr -d '[:space:]' | base64 -d 2>/dev/null | od -An -v -tx1 | tr -d ' \n')" || key=""
# OpenSSL 3.0 doesn't read a PKCS#8 with the public half in it, as these are: it is given the seed alone.
case "$key" in
  3053020101300506032b657004220420*) seed="${key:32:64}" ;;
  3051020101300506032b657004220420*) seed="${key:32:64}" ;;
  *) fail "PROJECTCRAFT_RELEASE_KEY isn't there, or isn't a release key: nothing was signed" ;;
esac

signature="$(openssl pkeyutl -sign -rawin -in "$sums" -keyform DER -inkey <(unhex <<<"302e020100300506032b657004220420$seed") | base64 -w0)"
if ! openssl pkeyutl -verify -rawin -in "$sums" -sigfile <(base64 -d <<<"$signature") \
  -pubin -keyform DER -inkey <(unhex <<<"302a300506032b6570032100$public") >/dev/null 2>&1; then
  fail "the signature doesn't hold by the key that copies of ProjectCraft trust: is it the one in use?"
fi
echo "$signature" >"$sums.sig"
echo "signed: $sums.sig"
