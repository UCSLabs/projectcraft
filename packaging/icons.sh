#!/usr/bin/env bash
# Regenerate every app icon from assets/app-icon/projectcraft.svg (and projectcraft-small.svg for 16
# and 24 pixels): the Windows .ico, the macOS
# .icns and the Linux hicolor tree. The outputs are committed, so builds never run this: change the
# SVG, run it, and commit what changed (every file is listed in ATTRIBUTION.md).
#
# Needs rsvg-convert (librsvg) and magick (ImageMagick 7).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../assets/app-icon"
APP_ID=io.github.ucslabs.projectcraft
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

drawing() { if [[ $1 -le 24 ]]; then echo projectcraft-small.svg; else echo projectcraft.svg; fi; }

rm -rf hicolor
for n in 16 24 32 48 64 128 256 512; do
  mkdir -p "hicolor/${n}x$n/apps"
  rsvg-convert -w "$n" -h "$n" "$(drawing "$n")" -o "hicolor/${n}x$n/apps/$APP_ID.png"
done
mkdir -p hicolor/scalable/apps
cp projectcraft.svg "hicolor/scalable/apps/$APP_ID.svg"
magick hicolor/{16x16,24x24,32x32,48x48,64x64,128x128,256x256}/apps/"$APP_ID.png" projectcraft.ico

# An .icns is "icns", its length, then a type, a length and a PNG for each size. macOS icons keep a
# margin: an 824 px body on a 1024 px canvas.
# shellcheck disable=SC2059 # the format is \xHH escapes of a number and nothing else
be32() { printf "\\x$(printf '%08x' "$1" | sed 's/../&\\x/g; s/\\x$//')"; }
: >"$work/body"
for pair in icp4:16 icp5:32 ic11:32 ic12:64 ic07:128 ic13:256 ic08:256 ic14:512 ic09:512 ic10:1024; do
  n="${pair#*:}"
  body=$((n * 824 / 1024))
  rsvg-convert -w "$body" -h "$body" "$(drawing "$n")" | magick - -background none -gravity center -extent "${n}x$n" -strip "PNG32:$work/$n.png"
  { printf '%s' "${pair%:*}"; be32 $(($(stat -c %s "$work/$n.png") + 8)); cat "$work/$n.png"; } >>"$work/body"
done
{ printf 'icns'; be32 $(($(stat -c %s "$work/body") + 8)); cat "$work/body"; } >projectcraft.icns
