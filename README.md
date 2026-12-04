# Purgo

**Keep the source. Lose the build.** Purgo finds rebuildable files, package
caches, and forgotten Git worktrees on Linux, macOS, and Windows.

## Quick start

```sh
cargo install --locked --path .  # Requires Rust and a C compiler
purgo                            # Preview this directory; changes nothing
purgo clean                      # Preview, confirm, then delete verified outputs and stale worktrees
```

Native [CI builds](.github/workflows/native.yml) also produce standalone
executables.

| Goal | Command |
|---|---|
| Preview another directory | `purgo ~/projects` |
| Clean another directory | `purgo clean ~/projects` |
| Clean without the prompt (required when stdin is not a terminal) | `purgo clean ~/projects --yes` |
| Also list protected paths | `purgo ~/projects -v` |
| Include recently modified outputs (default: skip changes within 7 days) | `purgo ~/projects --older-than 0` |
| Report files of at least 1 GiB for review (default: 50 MiB) | `purgo ~/projects --large 1GiB` |
| Clean only an exact preview match | `purgo clean ~/projects --candidate cli/target` |
| Stream a versioned JSONL preview | `purgo ~/projects --json` |
| Preview large-file compression (default threshold: 50 MiB) | `purgo ~/archives --compress=3` |
| Restore an archive beside itself, without overwriting | `purgo unpack example.log.zst` |
| Print a shell completion script | `purgo completions zsh` |

`purgo clean` rescans, prints the preview, and asks for confirmation before
deleting. Compression is opt-in and cannot be combined with `--candidate`.

## What Purgo finds

| Area | Examples |
|---|---|
| C / C++ | Make, CMake, and Meson build evidence; relocatable `.o` / `.obj` files paired with source |
| Rust and PHP | Cargo targets and Composer installs, including supported manifest and environment overrides |
| JavaScript and Python | npm, pnpm, Yarn, isolated Bun installs, bundler and test caches, and verified project-local package downloads |
| Julia, infrastructure, and developer tools | Project-local Julia precompile files, lockfile-verified Terraform/OpenTofu providers, registered pre-commit hook environments |
| Other build tools | Maven, Gradle, sbt, .NET, SwiftPM, Bazel, Zig, Mix, rebar3, and more — see [outputs and evidence by tool](docs/build-caches.md) |
| Git worktrees | Clean, branch-backed worktrees inactive for at least 7 days, including checkouts registered outside the scan directory |

This is evidence-based discovery, not deletion by directory name alone. A
configured output location tells Purgo where to look; generated contents still
have to match supported evidence. Purgo does not run project build scripts.
See the detailed [build-output guide](docs/build-caches.md).

## Read the preview

```text
Project tree
  ├─ cli/target/       Cargo manifest + build markers → CANDIDATE if protection checks pass
  ├─ cli/example.log   Large file, default scan       → REVIEW; left in place
  └─ sdk/.purgokeep    Explicit keep marker           → PROTECTED; keeps sdk/
```

| Label | Meaning |
|---|---|
| `CANDIDATE` | Recognized output eligible for deletion; the hint explains the evidence or rebuild path. |
| `WORKTREE` | Eligible linked checkout; removing it keeps its branch. |
| `PROTECTED` | Kept; the first reason is shown. Listed only with `-v`; otherwise counted in the summary. |
| `REVIEW` | Informational only — it does not authorize removal. |
| `COMPRESS` | Opt-in archive attempt; the original stays unless the archive is smaller and decodes byte-for-byte. |

Sizes are **logical bytes**, not estimates of disk space reclaimed. The preview
lists the largest entries first.

For example, in a workspace with a 1 KiB Cargo output, you can copy the
candidate path from the preview and remove just that output:

```console
$ purgo
CANDIDATE   1.0 KiB  "cli/target"  [cargo build [--release]]
1 candidate, 1.0 KiB
$ purgo clean --candidate cli/target
CANDIDATE   1.0 KiB  "cli/target"  [cargo build [--release]]
1 candidate, 1.0 KiB
Delete 1 output (1.0 KiB)? [y/N] y
DELETED     1.0 KiB  "cli/target"
Deleted 1 output (1.0 KiB).
```

## Safety and caveats

- In Git repositories, build outputs must be ignored and untracked to be
  eligible. Dirty, locked, detached, and current worktrees are kept.
- Put an empty `.purgokeep` file in a project to protect its directory and
  everything below it. A marker inside a candidate protects the whole
  candidate.
- `scan` and `clean` ask Git where registered worktrees live. External
  checkouts appear in previews with absolute paths. Worktrees are considered
  stale after 7 days by default; change the cutoff with
  `--older-than DUR` (e.g. `12h`, `2w`, `0`) on either command.
- Worktree age uses observable activity. Git does not record when you last
  read a file.
- Stop active builds before cleaning. Deletion is permanent, and ignored
  dependencies can still contain local edits. Revalidation and deletion are
  not atomic.

## Working on Purgo

| To check | Run |
|---|---|
| All rules and CLI workflows | `cargo test --locked` |
| One ecosystem, e.g. Terraform | `cargo test --locked --test ecosystems terraform::` |
| Code style and lints | `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings` |
| Scan and clean performance | `python3 tools/bench.py --baseline PATH_TO_OLD_BINARY --candidate PATH_TO_NEW_BINARY --seed 2027 --rounds 3 --worktrees` (use release builds) |

The benchmark checks the preview, deletion report, and surviving files on
fresh fixture trees. Times are for a warm filesystem.

## Further reading

[Package stores](docs/package-stores.md) · [Python wheels](docs/python-caches.md) ·
[Web caches](docs/web-caches.md) · [Compression measurements](docs/compression.md) ·
[Design notes](docs/cleanup-tool-research.md) ·
[Manifest-aware cleanup research](reports/Manifest%20aware%20cleanup%20opportunities.md)
