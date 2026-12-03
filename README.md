# Purgo

**Keep the source. Lose the build.** Find rebuildable files, package caches, and forgotten Git worktrees on Linux, macOS, and Windows.

```sh
purgo                  # Preview the current directory
purgo clean            # Delete verified outputs and stale worktrees here
purgo clean ~/projects # Clean a different directory
```

Install from this checkout with `cargo install --locked --path .` (Rust and a C compiler). Native [CI runs](.github/workflows/native.yml) also produce standalone binaries.

For a quick clean, `purgo clean` skips review-only checks and reports what it removes. Use `purgo ~/projects` for a read-only preview, or `purgo clean --verbose` to see the full preview during cleanup.

### What gets cleaned?

| In your project | What purgo looks for |
|---|---|
| C / C++ | Make, CMake and Meson build evidence; relocatable `.o` / `.obj` files paired with their source |
| Rust, PHP | Cargo targets and Composer installs, including supported manifest and environment overrides |
| JavaScript, Python | npm, pnpm, Yarn and isolated Bun installs, bundler and test caches, and verified project-local package downloads |
| Julia, infrastructure and developer tools | Project-local Julia precompile files, lockfile-verified Terraform and OpenTofu providers, and registered pre-commit hook environments |
| Other build tools | Maven, Gradle, sbt, .NET, SwiftPM, Bazel, Zig, Mix, rebar3 and more: [outputs and evidence by tool](docs/build-caches.md) |
| Git | Clean, branch-backed worktrees inactive for at least 7 days, including checkouts registered outside the scan directory |

**`CANDIDATE`** means eligible for deletion; **`PROTECTED`** tells you why something stays. **`REVIEW`** is informational. In Git, build outputs must be ignored and untracked. An empty **`.purgokeep`** protects its directory and everything below it. A marker inside a candidate keeps the whole candidate.

`scan` and `clean` ask Git where its worktrees live. External checkouts appear with absolute paths in the preview. Branches stay; dirty, locked, detached and current checkouts stay too. Use `--older-than-days 60` on either command to change the Git cutoff. Age is based on observable activity; Git doesn't record when you last read a file.

### Archive large files, or script the preview

```sh
purgo ~/projects --largest 3                          # Preview the largest candidates
purgo clean ~/projects --candidate cli/target         # Delete only this exact match
purgo ~/projects --json                               # One JSON object per line
purgo clean ~/archives --large-mib 100 --compress-large=3
purgo unpack ~/archives/example.log.zst               # Restore beside the archive; never overwrite
```

Compression is opt-in. Purgo replaces a file only after its smaller archive decodes byte-for-byte. Stop active builds before cleaning: deletion is permanent and ignored dependencies can contain local edits.

[Package stores](docs/package-stores.md) · [Python wheels](docs/python-caches.md) · [Web caches](docs/web-caches.md) · [Compression measurements](docs/compression.md) · [Design notes](docs/cleanup-tool-research.md)
