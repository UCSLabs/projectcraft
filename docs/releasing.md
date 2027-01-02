# Releasing ProjectCraft

> **Last reviewed:** 2026-10-16 · **Last updated:** 2027-01-02 · **Change:** minor (the release signature) · **Status:** in use from 0.1.0.

`.github/workflows/release.yml` and `package.yml` build, sign and draft a release, with the
scripts in `packaging/`. They are MailCraft's, under the rules below; a change that breaks one
of the rules is a security bug.

## Making a release

1. In a pull request: set `[workspace.package] version` in `Cargo.toml` (run any `cargo` command so
   `Cargo.lock` follows) and bring `packaging/release-notes.md` up to date. Merge it, and wait for CI on `main`.
2. Tag that commit and push the tag: `git tag -s v0.1.0 && git push origin v0.1.0`.
3. Approve the jobs that wait for the `release` environment (Windows, macOS, then the draft).
4. Check the draft's files against `SHA256SUMS.txt`, try one, and publish it.

A run that stops can be re-run. If it had made a draft already, delete the draft first.

**A dry run** builds the same files unsigned: Actions › Release › Run workflow, on any branch, or
any pull request that changes the packaging. The files are on the run's page for three days.

| System | Files | Signed with |
|---|---|---|
| Windows x64, x86, arm64 | `.msi`, `-portable.zip` | `WINDOWS_CERTIFICATE` (+ `_PASSWORD`), or `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_SIGNING_ENDPOINT`, `AZURE_SIGNING_ACCOUNT`, `AZURE_CERT_PROFILE` |
| macOS universal | `.dmg`, CLI `.zip` | `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`; notarized with `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` |
| Linux x86_64, aarch64 | `.AppImage` (+ `.zsync`), `.deb`, `.rpm`, `.tar.gz`, `.flatpak` | build provenance only |
| FreeBSD x86_64 | `.tar.gz`; left out with a warning if its build fails | build provenance only |
| Browser | `-web.zip`, a static site to host ([packaging/web](../packaging/web/README.md)) | build provenance only |

Without its secrets a file comes out unsigned (macOS: signed ad hoc) and the run says so. The
Azure sign-in needs a federated credential for this repository's `release` environment.

**Who can release:** the allow-list in `packaging/ci/release-gate.sh`, and the `release`
environment's required reviewers. Keep the two the same.

The general recipe for a Craft app is [craftrules `release/playbook.md`](https://github.com/storytold/craftrules/blob/main/release/playbook.md).

## Rules for the release workflow

1. **Signing secrets live only in a protected `release` environment.** Code-signing and
   notarization secrets (Apple, Windows/Azure) are environment secrets of an environment named
   `release`, never repository or organisation secrets. The environment has a required reviewer,
   and may deploy only from tags matching `v*`, which are protected so that only maintainers can
   create them. Only the job that signs uses the environment.
2. **Secrets are passed by name.** A called workflow gets the secrets it needs listed one by one,
   never `secrets: inherit`.
3. **A release is published as a draft.** The workflow creates the GitHub release as a draft with
   every file and a `SHA256SUMS.txt`; a maintainer checks it and publishes it by hand.
4. **A dry run gets no secrets.** Run by hand (`workflow_dispatch`) on a branch, or for a pull
   request that changes the packaging, the workflow
   builds everything unsigned and keeps the files as workflow artifacts. It never enters the
   `release` environment and never creates a release.
5. **The tag is the version.** The workflow refuses a tag that isn't the version in `Cargo.toml`
   (`[workspace.package] version`).
6. **Third-party tools are pinned.** Every action is pinned to a full commit SHA (as in every
   workflow here). Every tool downloaded during the build (packagers, signing tools, linters) is
   fetched at an exact version and checked against a sha256 written in the workflow before it runs;
   no `curl | sh`, no `latest`.
7. **Least privilege.** The workflow's default permissions are read-only; only the job that
   creates the draft release gets `contents: write`. Checkouts don't keep credentials
   (`persist-credentials: false`).
8. **Checked like every workflow.** zizmor runs on it with no unexplained ignores, and
   `cargo xtask ci` (including `cargo deny`) passes on the tagged commit, which is on `main`.
9. **A job that signs doesn't build.** Programs are compiled in jobs without secrets and handed on
   by digest (`packaging/ci/handoff.sh`); a job with a secret never runs `cargo` or what was built.

## The release keys

Copies from the `.msi` and the AppImage install their own updates from 0.3.0 on. They trust one only when
`SHA256SUMS.txt.sig` is a signature over `SHA256SUMS.txt` by the project's own ed25519 key. `release.yml` makes it
with `packaging/sign-sums.sh`, which fails the release if the key is missing or isn't the one copies trust. There are
two keys: the one in use, and a spare for when the first is lost or stolen. Both public keys are `RELEASE_KEYS` in
`crates/net/src/download.rs`, the one in use first.

1. `cargo xtask release-key new <folder>`, with a folder outside the repository, writes the two
   private keys and prints the two public ones. It never writes over keys that are there.
2. Put the one in use in the `release` environment, and nowhere else online:
   `gh secret set PROJECTCRAFT_RELEASE_KEY --env release < <folder>/projectcraft-release-key-in-use.pkcs8.b64`.
3. Keep both private keys offline, in two places. `cargo xtask release-key check <file>` on each
   copy prints its public key, which must be the one printed in step 1. Then delete the folder.

If both private keys are lost, copies already out can't update themselves again.

**When the one in use is lost or stolen:** put the spare in the `release` environment, make a new spare, and put both
public keys in `RELEASE_KEYS`, the old spare first. Copies already out trust that release by the spare.

**What copies rely on:** a file keeps its name (`projectcraft-<version>-windows-x64.msi`, `-linux-x86_64.AppImage` and
so on), the newest stable release is the one GitHub calls latest, and a release that fixes a security problem names
its advisory (`GHSA-...`) in its notes, which makes ProjectCraft say so. Plans: raise `FORMAT_VERSION` when an older
version would do harm to a newer plan. It refuses one with a higher number and leaves the file alone; within the same
number it drops what it doesn't know when it saves, which is what going back warns of.

## Before the first release (repository settings)

These are settings, not files, so the workflow can't set them:

- Create the `release` environment with a required reviewer and a deployment rule for `v*` tags.
- Protect `v*` tags (a tag ruleset) so only maintainers can create, move or delete them.
- Keep private vulnerability reporting on (`SECURITY.md` relies on it).

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-10-16 | major | First version: no release workflow yet; the rules it must follow |
| 2026-12-24 | major | The release workflow, how to make a release, and rule 9 |
| 2026-12-25 | minor | The browser version |
| 2026-12-26 | patch | 0.1.0: Windows signed through Azure, macOS not yet |
| 2027-01-02 | minor | The release keys |
| 2027-01-02 | minor | The signature, and what copies that update themselves rely on |
