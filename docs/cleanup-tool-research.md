# Cleanup-tool and filesystem research

**Baseline:** buildshed `fbeceab`, Rust 1.97.1; updated 2026-12-01. `scan --json` implemented; metadata optimizations remain experiments.

## Patterns worth borrowing

| Tool / source | Lesson |
|---|---|
| [Kondo](https://github.com/tbillington/kondo) | Project-level subtotals useful; nested candidates must count once. |
| [npkill JSON](https://github.com/voidcosmos/npkill/blob/main/docs/json-output.md) / [profiles](https://github.com/voidcosmos/npkill/blob/main/docs/profiles.md) | Read-only JSON Lines with stable reasons/lossless paths permits consumer-side grouping; see [Buildshed’s common tasks](../README.md#common-tasks). |
| [pre-commit gc](https://github.com/pre-commit/pre-commit/blob/main/pre_commit/commands/gc.py) | Ownership index works only for owned caches; a root scan cannot prove shared-store entries unused. |
| [cargo-sweep](https://github.com/holmgr/cargo-sweep) | Targeted Cargo trimming is different from archive preparation; age cannot override keep/tracked evidence. Project states unmaintained. |

## Peer survey (2026-12-04)

Surveyed for the CLI redesign: [kondo](https://github.com/tbillington/kondo), [npkill](https://github.com/voidcosmos/npkill), [cargo-clean-all](https://github.com/dnlmlr/cargo-clean-all), [clean-dev-dirs](https://github.com/TomPlanche/clean-dev-dirs), [dua-cli](https://github.com/Byron/dua-cli) and [Mole](https://github.com/tw93/Mole).

| Adopted | Seen in | In buildshed |
|---|---|---|
| Confirmation prompt | cargo-clean-all, clean-dev-dirs, npkill | `buildshed clean` previews, then asks `[y/N]`; `--yes` skips it and is required without a terminal. |
| Human sizes | kondo, npkill, dua-cli | Previews print `209.8 MiB`, not raw bytes. `--json` keeps exact byte counts. |
| Filter by tool | npkill and clean-dev-dirs profiles | `--only cargo,node`; names are listed in [build-caches.md](build-caches.md#tool-names). |
| Project staleness | kondo `--older`, Mole | `--older-than DUR` (default `7d`) protects outputs and worktrees modified within DUR. |
| Shell completions | kondo | `buildshed completions <shell>`. |

| Not adopted | Reason |
|---|---|
| Interactive TUI | The preview, `--candidate` and `--json` cover selection without a second interface to keep safe. |
| Move to trash | Archival needs the space back; trash keeps the bytes and its semantics differ per OS. |
| Config file | A destructive tool should behave the same everywhere; flags and `.buildshedkeep` are visible at the call site and in the tree. |
| Exclude globs | `.buildshedkeep` lives with the project it protects; globs drift from the tree. |
| Parallel outer walk | See [measurement results](#measurement-results): the cost is inside candidates, not in discovery. |
| [gix](https://github.com/GitoxideLabs/gitoxide) instead of the Git CLI | The `git` binary defines ignore, tracking and worktree state; a second implementation adds a large dependency and a source of disagreement. |

## Filesystem cost and safe experiments

Five-project copy: **9 candidates / 1,439,353,734 logical bytes**. Instrumented disposable macOS arm64 build: **36,465** `EntryMetadata::read`, **2,868** `administrative_reason`, **6,375** `present` calls (overlapping function-entry counts, not syscalls or timings). See [`tree::entry_sizes`](../src/fs/tree.rs), [`EntryMetadata`](../src/fs/mod.rs).

| OS | Candidate experiment | Invariants / measurement |
|---|---|---|
| Windows | [`DirEntry::metadata`](https://doc.rust-lang.org/std/fs/struct.DirEntry.html#method.metadata) during discovery; compare path-based metadata, count queries with ETW/NTFS. Rust says entry metadata needs no extra Windows syscall. | Check directory and reparse bits; outside junction protects candidate. Fresh pre-removal checks; test dangling links/mounts. |
| Linux | Compare current fused [`statx`](../src/fs/mod.rs) with [rustix relative statx](https://github.com/bytecodealliance/rustix/blob/main/src/fs/statx.rs); count allocations, `strace -c`, elapsed time and directory-FD cost. | Preserve no-follow, returned-mask checks, mount ID on files and directories; device number/`d_type` cannot exclude same-device bind mounts. |
| macOS | Measurement-only [getattrlistbulk](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man2/getattrlistbulk.2) vs APFS `read_dir` + metadata; test another volume. | Validate bounds/masks, use logical length, fallback without lost/duplicate entries; don't mix bulk/readdir on one descriptor. |

[`walkdir` max-open](https://docs.rs/walkdir/latest/walkdir/struct.WalkDir.html#method.max_open) can limit open dirs but doesn't replace per-edge mount checks; retain [`remove_dir_all`](https://doc.rust-lang.org/std/fs/fn.remove_dir_all.html) rather than invent a recursive deleter.

## Measurement results

Release comparisons: macOS arm64/APFS, Rust 1.97.1, paired candidate/baseline medians (lower better). Fresh copies are not cold filesystem caches.

| Experiment | Results | Decision |
|---|---|---|
| Reuse metadata in discovery descent | 6 warm real pairs **1.009×**; 4 generated pairs scan **0.975×**, clean **0.925×**. | No outer-walk special case; leaves inside candidates are the costly area. |
| `DirEntry::metadata()` in candidate measurement | 8 real warm pairs **0.974×** (319→311 ms); 6 generated worktree pairs (seeds `263819`, `720457`): scan **0.997×** (0.913–1.074), clean **0.985×** (0.714–1.037). Expected outputs/survivors matched. | Small real win; insufficient for divergent traversal. Cross-build does not validate NTFS. Retain Linux fused statx. |
| Reusable JSON line buffer | 12 piped pairs: 6,576 records **0.902×** (0.488–1.486); 14-record scan **0.935×** (0.799–1.334); output matched. | Keep one serialized record per `write_all`; no per-line flush or whole-report buffering. Ranges span 1; no general speed claim. |
| Final acceptance vs original | 3 reserved seeds (`67128293`,`57448962`,`89692384`), 4 pairs each with worktrees: text scan **0.984×** (0.887–1.088), clean **0.999×** (0.937–1.105). 4 fresh real-copy pairs: scan **1.068×** (0.980–1.417), clean **1.006×** (0.895–1.076). Text and survivors matched. | Ship reporting capability, not a speedup claim. |

Python grouped JSON findings: 4 top-level dirs, 9 findings = exact **1,439,353,734 B**; **1,212,107,607 B** under `flexfloat-rs`. Candidate plan remains in memory; streaming is output-only.

**Benchmark practice:** [MetaFS](https://doi.org/10.1145/3149393.3149401) and [TABLEFS](https://www.usenix.org/conference/atc13/technical-sessions/presentation/ren) study stable/shared metadata, not APFS cleaners. Reuse within one enumeration; eligibility can change. TOCTTOU ([study](https://www.usenix.org/legacy/event/fast05/tech/full_papers/wei/wei_html/)): scan is observation, not authorization. Benchmark cautions: [Traeger](https://doi.org/10.1145/1367829.1367831), [Mytkowicz](https://doi.org/10.1145/1508284.1508275), [Kalibera/Jones](https://doi.org/10.1145/2555670.2464160). Randomize paired trees, publish seed/ranges, inspect survivors; runs/seeds aren't independent populations.

JSON path precedent: [ripgrep printer](https://github.com/BurntSushi/ripgrep/blob/master/crates/printer/src/json.rs). Native-unit arrays preserve exceptional names/unpaired Windows surrogates at higher wire size; scripts must check process status and final summary. Output stays in `scan/report.rs`; short-lived walker owns traversal/Git/reporting; cleanup receives plan only. Keep rule signatures, VCS checks and worktree revalidation separate. Shared-cache GC, age trimming and persistent indexes need ownership/freshness evidence.

**Recheck:** one prototype at a time with [`tools/bench.py`](../tools/bench.py), unseen seeds, randomized pairs, fresh real copies; report scan/clean separately. Validate paths/reasons/sizes/survivors natively, including mount/reparse edges, unreadable entries and changed markers. Record commit, OS/filesystem, Rust version, result.
