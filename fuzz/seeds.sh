#!/usr/bin/env bash
# Plans to start fuzzing from: the test fixtures, and the sample project in every format it exports.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p fuzz/corpus/import fuzz/corpus/open
cp crates/interchange/tests/fixtures/*.{xml,csv} crates/interchange/tests/fixtures/parity/*.xml fuzz/corpus/import/
cp crates/engine/tests/fixtures/m1/*.projectcraft fuzz/corpus/open/
for file in sample.xml sample.csv sample.txt sample.xlsx sample.mpp; do
  format="${file#sample.}"
  if [ "$format" = xml ]; then format=mspdi; fi
  cargo run -q --release -p projectcraft-cli -- export --sample --format "$format" "fuzz/corpus/import/$file"
done
cargo run -q --release -p projectcraft-cli -- run --sample --save fuzz/corpus/open/sample.projectcraft
