# purgo

Latin for “I cleanse.” **P**rune **U**nneeded **R**edundant **G**enerated **O**utput.

`purgo` finds rebuildable artifacts in project trees. Run `purgo` for a read-only preview, or `purgo clean ROOT` to permanently delete recognized outputs. It does not run project code.

Formerly `archive-clean`: update scripts to call `purgo`. Existing `.archive-clean-keep` markers and legacy recovery manifests keep their original names and behavior.

## Install from this checkout

From the directory containing `Cargo.toml`, run:

```sh
cargo install --locked --path .
```

Building requires Rust, Cargo, and a target C compiler (for example MSVC Build Tools on Windows). The resulting `purgo` executable includes Zstandard; users do not need a codec installation. Then, for example:

```sh
purgo scan ~/projects --large-mib 100
purgo clean ~/projects
```

The [native build workflow](.github/workflows/native.yml) also attaches a standalone executable for each tested OS and runner architecture to successful workflow runs. Choose the artifact matching your system; on Unix, run `chmod +x purgo` after extracting it.

## What the scan means

- **CANDIDATE** is a directory matching a tool-specific rule. In a Git checkout it must also be ignored and contain no indexed files. Outside version control, the tool markers alone are used.
- **PROTECTED** means a directory and its descendants will not be selected for cleanup. The bracketed reason is the first blocking condition found, for example `[contains tracked files]`, `[not ignored by Git]`, or `[keep marker]`. It is not an exhaustive diagnostic.
- **REVIEW** is an individual large file (50 MiB by default) or a known report, cache marker, or archive housekeeping file. Review entries are informational; they do not authorize deletion.
- **COMPRESS** appears only with `--compress-large`. It means purgo can *try* replacing that file with a smaller, verified `.zst` archive.

### Compress large files during cleanup

```sh
purgo scan  ~/archives --large-mib 100 --compress-large=7
purgo clean ~/archives --large-mib 100 --compress-large=7
purgo unpack ~/archives/example.log.zst  # Recreate example.log; leave the archive in place
```

Compression is **off by default**. `--compress-large` selects level **3**; `--compress-large=1` through `=10` select Zstandard compression effort, and `=0` turns it off. Higher levels typically take longer and need not produce a smaller result. `--large-mib` defaults to 50. Linux, macOS, and Windows builds use the same embedded codec. Older `.zst` archives still work with `purgo unpack`, and newly written archives can also be opened with standard Zstandard tools.

Use it for inactive, byte-oriented data. **This changes filenames**: `example.log` becomes `example.log.zst`. Restoration recovers file contents, not original permissions, timestamps, or filesystem layout. Stop writers and preview with the same flags before cleaning. Usual directory deletions still happen first. A keep marker protects its subtree; in Git, both the source and archive names must be ignored and untracked. Links, executables, owner-read-only files, underallocated files detected from block counts, and files with disallowed extended metadata are left alone. Purgo does not overwrite existing archives.

Purgo writes a private temporary file beside the source, decompresses it to compare every byte, and only publishes it if both its length and allocated block count are smaller. Publication and source removal are separate: an interruption can leave **both** files. Purgo leaves such collisions for review on a retry. The reported difference is in *logical bytes*, not guaranteed free space on a filesystem with snapshots or shared extents. See the [design and measurements](docs/compression.md).

On Windows, purgo skips files with alternate data streams (including `Zone.Identifier`), extended attributes, hard links, or special attributes such as EFS encryption, NTFS compression, or reparse points. It compares owner, group, access-control list and mandatory integrity labels before writing archive data. Privileged auditing rules and other filesystem-specific metadata are outside the archive format. Use a keep marker for trees that depend on them. See the [portable codec comparison and benchmarks](reports/Portable%20compression%20for%20purgo.md).

### Machine-readable preview

`purgo scan ROOT --json` writes **JSON Lines**, one versioned object per line. For example, a protected output and the final totals might look like this:

```jsonl
{"v":1,"type":"protected","path":{"text":"target"},"reason":"tracked_files"}
{"v":1,"type":"summary","candidates":0,"bytes":0}
```

`candidate` carries `bytes` and a rebuild `hint`; `worktree` carries `bytes` and `branch`; `review` carries `bytes`; `protected` carries a machine-readable `reason`. Paths are relative to the scan root. If a name is not Unicode, `path` contains `unix_bytes` (byte values) or `windows_wide` (UTF-16 code units) instead of `text`. Byte counts are exact JSON integers and may exceed a floating-point reader's precision.

A successful scan, including an empty one, ends with a `summary` counting both artifact and worktree candidates. Check the exit status as well: a traversal error can leave earlier findings on stdout, and a write failure can truncate the last line. Diagnostics go to stderr. `clean` performs its own scan and does not accept a report as input.

With compression enabled, `compress` carries the source `path`, `bytes`, and `level`. The summary adds `compression_candidates` separately; the existing `candidates` and `bytes` fields still describe directory removals.

Language coverage uses the [RedMonk January 2025 top 20](https://redmonk.com/sogrady/2025/06/18/language-rankings-1-25/) as a fixed baseline. Rules look for tool-specific markers, usually both an owning project file and evidence inside an output directory. Generic directories such as `dist`, `release`, and `bin` are not selected by name alone.

| Languages / tools | Recognized outputs |
|---|---|
| JavaScript, TypeScript, CSS | npm, pnpm, Yarn Classic `node_modules`; Parcel cache; the webpack cache inside a confirmed Next.js production build |
| Python | `venv` / `.venv` with dependency declarations; pytest, mypy and Ruff caches; `__pycache__` only when every file is CPython bytecode with a matching regular source file |
| Java, Kotlin, Scala | Maven `target`, Gradle `build`, sbt `target` |
| PHP, Go, Ruby | Composer `vendor`, PHPUnit cache, Go module `vendor`, Bundler `vendor/bundle`, Jekyll and Bootsnap caches |
| C#, C, C++, Objective-C | .NET `obj`; CMake `build` / `out` |
| Swift, Dart | SwiftPM `.build`; `.dart_tool`, build_runner intermediates and Flutter test kernel cache |
| R, Shell | R package check directories; Autoconf `autom4te.cache` |
| PowerShell | Review-only Pester `TestResults.xml` |
| Rust | Cargo `target` |

### Library coverage and files worth reviewing

The audit covers 100 [Python packages](docs/python-library-coverage.md), 100 [Rust crates](docs/rust-library-coverage.md), and ten entries per other language: [web](docs/web-library-coverage.md), [native and JVM](docs/native-library-coverage.md), and [system and scripting](docs/system-library-coverage.md). Each inventory explains its source and popularity measure. Libraries that compile into the same Cargo, Maven, or CMake tree share one rule. A package name alone is never a cleanup signature.

Below the size threshold, `scan` also reports:

- Coverage and test reports beside Python project markers; `*.profraw` beside `Cargo.toml`; `.trx` and `.binlog` beside .NET project files or directly in `TestResults`.
- Lint and TypeScript build metadata beside `package.json` or `tsconfig.json`, `.phpunit.result.cache` beside `composer.json`, and Pester reports beside a test suite.
- `*-checkpoint.ipynb` in `.ipynb_checkpoints`, `CACHEDIR.TAG` in otherwise unrecognized trees, and `.DS_Store` or `Thumbs.db`. A cache tag alone is not permission to delete its parent.

Shared package stores, downloaded models, database files, migrations, snapshots and deployment bundles have no new name-based removal rules. They can contain the only copy of user data. Jujutsu (`.jj`) metadata is excluded, and candidates in Jujutsu workspaces are protected even when a colocated Git repository ignores them.

Local patches in ignored dependencies, undeclared packages, and unpublished dependencies cannot be identified reliably from directory markers. Manifests and locks are not proof that all contents are disposable; unknown files inside a matched output directory may also be deleted. Review candidates and their contents before cleanup.

## Scan and clean

Run `scan ROOT` to preview candidates, protected paths, and review-only files. When the preview is acceptable, `clean ROOT` rescans and revalidates candidates, then permanently deletes them immediately. It creates no quarantine and has no undo. Stop builds and all other writers before scanning and cleaning; concurrent changes can make the preview stale.

An output containing the cleaner's current working directory is protected. For example, if you run `clean ../..` from `target/debug`, the enclosing Cargo `target` stays in place. To clean it, run the command from the project root instead.

To opt a project out, create an empty `.archive-clean-keep` in its root. You can commit the file so it survives dependency reinstalls. Its presence protects the containing directory and everything below it, even if you start the scan in a subdirectory. A marker **inside** a candidate also prevents removal of the entire candidate (including a linked worktree); sibling candidates outside it remain eligible. The marker has no syntax and its contents are never read. Protected files can still appear in the review list. Cleanup rechecks marker protection before each deletion.

`scan ROOT --worktrees` previews whole linked checkouts as **WORKTREE** entries. `clean ROOT --worktrees` removes those checkouts through Git without `--force`. Both the linked checkout and its main checkout must be inside `ROOT`. The scan root itself, the main checkout, locked or detached worktrees, and any checkout containing the current working directory are kept. Uncommitted changes, including ignored and untracked files, also keep a checkout out of the removal list.

Branches stay in the main repository. For example, to recreate a removed checkout of `feature-x`, run `git worktree add ../feature-x feature-x` from the main checkout. Normal artifact cleanup still applies inside retained checkouts: if an ignored build output was the only reason to keep a checkout, preview again after cleaning it. Missing checkout registrations are not globally pruned.

Recognition combines tool-specific rules, version-control checks, and mount policy. In ordinary build-output directories, nested project markers are protected rather than deleting nested projects as part of the parent output. A failed clean can leave some candidates deleted and others untouched; inspect the error, rescan, and decide what to do next. Rescanning does not recover deleted data.

`restore QUARANTINE` remains only for recovery directories created by older versions that moved items into quarantine. New clean runs do not create recovery data, and restore cannot recover their deletions.

## Implementation and extending rules

`src/main.rs` defines the CLI. `src/scan.rs` owns the in-memory cleanup plan. Its `delete(self)` method in `src/scan/clean.rs` consumes the plan and revalidates each candidate before removal. The scanner and legacy recovery reader share a validated relative-path type. A recovery manifest cannot be passed to the deletion path.

Discovery can reuse Git index information across sibling projects. Those caches last for one walk and are discarded before deletion; tracked paths and ignore rules are checked again for each removal. Wide output trees are measured in bounded batches with up to four concurrent readers. Deletion stays sequential.

Choose the extension point by what the CLI should do:

- **New language or build tool:** add a recognizer like `src/rules/cargo.rs` and register it in `src/rules/mod.rs`. Declare its project markers, check the output signature with the symlink-safe helpers, and return the rebuild hint and nested-project policy. Cover the signature and a near miss in `src/rules/tests.rs`. No change to the scanner or removal code is needed.
- **Review-only file:** put the filename predicate with the language rule and enable it for the appropriate directories in `src/rules/review.rs`. The scanner uses these predicates for display; they are not consulted when building a removal plan.
- **New protection check:** return a `Protection` variant when a check finds a reason to keep a candidate. Its `Display` implementation in `src/protection.rs` supplies the wording for preview and cleanup. If the check itself fails (for example, an unreadable directory), propagate the error rather than reporting a protection reason.
- **New removal operation:** add an `Action` variant in `src/removal.rs` carrying the evidence needed to perform it. The compiler identifies the matches that need a tree policy, preview description, revalidation, and deletion behavior. Generated directories use filesystem removal; linked checkouts use Git. Both share the same containment, identity, and size checks.

Run `cargo test` to exercise scanning, Git protections, cleanup, and legacy restoration.

See the [cleanup-tool and filesystem research notes](docs/cleanup-tool-research.md) for upstream comparisons, measured call counts, and experiments awaiting native-platform validation.
