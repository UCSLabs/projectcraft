#!/usr/bin/env bash
# The release gate lets through a tag pushed by someone on the list, and nothing else.
set -euo pipefail
gate="$(dirname "${BASH_SOURCE[0]}")/release-gate.sh"
# try <SIGN> <event> <ref> <actor> <re-run by>
try() { env -u SIGN ${1:+"SIGN=$1"} GITHUB_EVENT_NAME="$2" GITHUB_REF="$3" GITHUB_ACTOR="$4" GITHUB_TRIGGERING_ACTOR="$5" bash "$gate" >/dev/null 2>&1; }
yes() { try "$@" || { echo "::error::the gate refused: $*"; exit 1; }; }
no() { if try "$@"; then echo "::error::the gate let through: $*"; exit 1; fi; }
yes true push refs/tags/v1.2.3 benandez benandez
yes true push refs/tags/v1.2.3 BenAndez benandez
yes false pull_request refs/pull/1/merge someone someone
no true push refs/tags/v1.2.3 someone benandez
no true push refs/tags/v1.2.3 benandez someone
no true push refs/heads/main benandez benandez
no true workflow_dispatch refs/tags/v1.2.3 benandez benandez
no "" workflow_dispatch refs/heads/main benandez benandez
no true push refs/tags/v1.2.3 "" ""
echo "the release gate holds"
