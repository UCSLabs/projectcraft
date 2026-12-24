#!/usr/bin/env bash
# The release gate (docs/releasing.md): the first step of every job that holds signing material,
# and of release.yml's `version` job. It stops the job unless the run was started by pushing a
# `v*` tag, by someone on the allow-list below, and was not re-run by anyone else.
#
#   SIGN=false   the job signs nothing (a dry run): it goes on, and says so. Anything else, or
#                nothing, means the run is checked.
#
# The runner gives GITHUB_EVENT_NAME, GITHUB_REF, GITHUB_ACTOR (who started the run) and
# GITHUB_TRIGGERING_ACTOR (who started this attempt: a re-run's).
set -euo pipefail

# Who may make a release, in lower case. A change here is a change to who can sign: the `release`
# environment's required reviewers (the boundary GitHub itself enforces) are changed to match.
allowed=(benandez)

die() {
  echo "::error::$*" >&2
  exit 1
}

if [[ "${SIGN-}" == false ]]; then
  echo "not signing: a dry run, nothing to gate"
  exit 0
fi

[[ "${GITHUB_EVENT_NAME-}" == push ]] || die "a release is started by pushing a tag, not by ${GITHUB_EVENT_NAME:-nothing}"
case "${GITHUB_REF-}" in refs/tags/v*) ;; *) die "a release is built from a v* tag, not ${GITHUB_REF:-nothing}" ;; esac

on_list() {
  # Not ${1,,}: the macOS runner's bash is 3.2.
  local who a
  who="$(printf '%s' "$1" | LC_ALL=C tr '[:upper:]' '[:lower:]')"
  for a in "${allowed[@]}"; do
    [[ "$who" == "$a" ]] && return 0
  done
  return 1
}
on_list "${GITHUB_ACTOR-}" ||
  die "'${GITHUB_ACTOR-}' started this run and is not on the release allow-list (packaging/ci/release-gate.sh)"
on_list "${GITHUB_TRIGGERING_ACTOR-}" ||
  die "'${GITHUB_TRIGGERING_ACTOR-}' re-ran this run and is not on the release allow-list (packaging/ci/release-gate.sh)"

echo "a release run for ${GITHUB_REF#refs/tags/}, started by $GITHUB_ACTOR (this attempt by $GITHUB_TRIGGERING_ACTOR)"
