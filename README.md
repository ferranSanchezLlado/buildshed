# purgo

**Keep the source. Lose the build.** Find rebuildable files, package caches, and forgotten Git worktrees on Linux, macOS, and Windows.

```sh
purgo                         # Preview the current directory
purgo scan ~/projects         # See what can go, how big it is, and why
purgo clean ~/projects        # Recheck the candidates and delete them
```

Install from this checkout with `cargo install --locked --path .` (Rust and a C compiler). Native [CI runs](.github/workflows/native.yml) also produce standalone binaries.

### What gets cleaned?

| In your project | What purgo looks for |
|---|---|
| C / C++ | Make, CMake and Meson build evidence; relocatable `.o` / `.obj` files paired with their source |
| Rust, PHP | Cargo targets and Composer installs, including supported manifest and environment overrides |
| JavaScript, Python | npm, pnpm, Yarn and isolated Bun installs, bundler and test caches, and verified project-local package downloads |
| JVM, .NET and more | Maven, Gradle and sbt outputs, .NET restore assets, SwiftPM builds, Dune output and other [build caches](docs/build-caches.md) |

**`CANDIDATE`** means eligible for deletion; **`PROTECTED`** tells you why something stays. **`REVIEW`** is informational. In Git, build outputs must be ignored and untracked. An empty **`.purgokeep`** protects its directory and everything below it. A marker inside a candidate keeps the whole candidate.

### Find that other checkout

```sh
purgo worktrees ~/projects/app                        # List registered checkouts, wherever they live
purgo worktrees ~/projects/app --older-than-days 60 --clean
```

Git supplies the paths. Purgo keeps the branches and skips dirty, locked, detached, and current checkouts. The default cutoff is 30 days since observable checkout or Git activity; Git doesn't record when you last read a file.

### Archive large files, or script the preview

```sh
purgo scan ~/projects --json                          # One JSON object per line
purgo clean ~/archives --large-mib 100 --compress-large=3
purgo unpack ~/archives/example.log.zst               # Restore beside the archive; never overwrite
```

Compression is opt-in. Purgo replaces a file only after its smaller archive decodes byte-for-byte. Stop active builds before cleaning: deletion is permanent and ignored dependencies can contain local edits.

[Package stores](docs/package-stores.md) · [Python wheels](docs/python-caches.md) · [Web caches](docs/web-caches.md) · [Compression measurements](docs/compression.md) · [Design notes](docs/cleanup-tool-research.md)
