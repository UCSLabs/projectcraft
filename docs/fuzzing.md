# Fuzzing

> **Last reviewed:** 2026-12-25 · **Last updated:** 2026-12-25 · **Change:** major (first version)

Everything ProjectCraft reads from a file is hostile until shown otherwise ([threat model](threat-model.md)). Beside the property tests, two fuzz targets look for a file that crashes it, hangs it or takes all the memory:

| Target | Reads |
|---|---|
| `import` | Microsoft Project `.mpp` and XML, Excel workbooks, CSV and text. A plan that is read is scheduled, saved and opened again |
| `open` | ProjectCraft's own files, the same way |

They need Linux, nightly Rust and `cargo install cargo-fuzz --locked`:

```
fuzz/seeds.sh                    # plans to start from
cargo +nightly fuzz run import   # until it finds something, or Ctrl+C
```

GitHub runs both for five minutes on a pull request that touches the code that reads files, and for longer every week (`.github/workflows/fuzz.yml`). A crash leaves the file that made it in `fuzz/artifacts/`. If the crash could harm someone, report it as [SECURITY.md](../SECURITY.md) says, not in a public issue. A fix comes with a regression test of its own, so the fuzz crate is never needed to check it.

The `fuzz` crate is a workspace of its own: nothing the program ships depends on it, or on `libfuzzer-sys`.

## Revision history
| Date | Change | Summary |
|---|---|---|
| 2026-12-25 | major | First version |
