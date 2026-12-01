# Cleanup tools and filesystem research

Baseline: purgo `fbeceab`, Rust 1.97.1. **Updated 2026-12-01:** `scan --json` is implemented; the native metadata changes remain experiments. See the [evaluation](#implementation-and-evaluation) for results and limits.

## What other tools do well

| Tool | Useful difference | What fits purgo |
|---|---|---|
| [Kondo](https://github.com/tbillington/kondo) (Rust) | Groups cleanup around recognizable projects and their build products. | Try a **per-project preview subtotal**. Check it on mixed-language repositories: each candidate must count once, even when projects nest. |
| [npkill](https://github.com/voidcosmos/npkill/blob/main/docs/json-output.md) (TypeScript) | Offers machine-readable scan results and [profiles with target-specific markers](https://github.com/voidcosmos/npkill/blob/main/docs/profiles.md). | Implemented a read-only [JSON Lines preview](../README.md#machine-readable-preview) with stable reasons and lossless paths. Consumers can group findings without adding grouping or path-based deletion to the CLI. |
| [pre-commit `gc`](https://github.com/pre-commit/pre-commit/blob/main/pre_commit/commands/gc.py) (Python) | Joins cached repositories and revisions against registered configurations instead of inferring usage from timestamps. | An ownership index makes sense when the tool *owns* the cache. Purgo has no complete consumer registry; a scan of one root cannot prove a shared package store is unused. |
| [cargo-sweep](https://github.com/holmgr/cargo-sweep) (Rust) | Trims selected Cargo artifacts instead of removing an entire `target`. Its README flags the project as unmaintained. | Partial trimming answers a different question from archive preparation. If requested, give it its own preview and selection policy; age should not override a keep marker or tracked contents. |

## Where filesystem work occurs

On the existing five-project copy, a read-only scan with the default flags found **9 candidates, 1,439,353,734 logical bytes**. In a disposable build, counters at function entry recorded **36,465 `EntryMetadata::read` calls**, **2,868 `administrative_reason` calls**, and **6,375 `present` calls**. These are overlapping Rust call counts on macOS arm64, not syscall counts, timings, or Windows/Linux measurements. They identify a place to investigate: metadata collection in [`tree::entry_sizes`](../src/tree.rs) and [`EntryMetadata`](../src/boundary.rs).

| Target | First experiment | What must remain true |
|---|---|---|
| **Windows — first choice** | Build size/type/boundary metadata from [`DirEntry::metadata`](https://doc.rust-lang.org/std/fs/struct.DirEntry.html#method.metadata) during discovery. Rust documents that on Windows this needs no extra system call. Compare with today's `symlink_metadata(entry.path())`; use ETW to count metadata queries on native NTFS. | Inspect both directory and reparse-point attribute bits; a junction leading outside the tree must protect the enclosing candidate. Keep pre-removal checks fresh. Test dangling links and mounted folders, not just ordinary files. |
| **Linux — keep the fused query** | Today's [`statx`](../src/boundary.rs) already requests type, logical size, and mount ID together. An alternative is [rustix's directory-relative `statx`](https://github.com/bytecodealliance/rustix/blob/main/src/fs/statx.rs) with an open parent and child name. Compare allocation counts, `strace -c` and elapsed time, including the cost and lifetime of directory FDs. | Preserve no-follow flags, the returned-field mask checks, and mount ID on **files as well as directories**. `d_type` or device number alone cannot rule out a same-device bind mount. |
| **macOS — higher cost, test last** | Prototype [Apple's `getattrlistbulk`](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man2/getattrlistbulk.2) for *measurement only*. Batch names, types, device identity and logical data lengths. Compare against `read_dir` plus entry metadata on APFS; test a volume with different attribute support. | Validate record bounds and returned attribute masks. Never substitute allocated size for file length. On incomplete data, fall back without dropping or double-counting entries; do not mix `readdir` and bulk reads on one descriptor. |

[`walkdir`](https://docs.rs/walkdir/latest/walkdir/struct.WalkDir.html#method.max_open) offers a useful open-directory limit for deep trees. Its general traversal policy is not a replacement for purgo's per-edge mount checks. Likewise, keep [`std::fs::remove_dir_all`](https://doc.rust-lang.org/std/fs/fn.remove_dir_all.html) for the actual deletion: enumeration optimizations do not justify introducing a custom recursive deleter.

## What transfers from the literature

| Source | Result or principle | Decision for purgo |
|---|---|---|
| Shaffer & Thain, [MetaFS](https://doi.org/10.1145/3149393.3149401) (2017); Ren & Gibson, [TABLEFS](https://www.usenix.org/conference/atc13/technical-sessions/presentation/ren) (2013) | Local indexing can cut metadata traffic for a stable shared installation; changing the filesystem's metadata layout can accelerate metadata-heavy workloads. | Neither study measures a user-space cleaner on APFS. Test reusing **one enumeration's** metadata. Do not persist eligibility: an ignore rule, index entry, or deep keep marker can change while the candidate directory appears unchanged. |
| Wei & Pu, [An Anatomical Study of filesystem TOCTTOU](https://www.usenix.org/legacy/event/fast05/tech/full_papers/wei/wei_html/) (2005) | A later pathname operation need not refer to the object previously checked. | A scan record is an observation, not authorization. Keep scan reports out of the deletion API. Retain fresh checks and the documented quiescent-tree requirement; a directory FD alone would not freeze a subtree or Git index. |
| Traeger et al., [A Nine Year Study of File System and Storage Benchmarking](https://doi.org/10.1145/1367829.1367831) (2008); Mytkowicz et al., [Producing Wrong Data Without Doing Anything Obviously Wrong!](https://doi.org/10.1145/1508284.1508275) (2009) | Workload composition, cache state, and experimental setup can change conclusions. | Pair equivalent trees, randomize balanced AB/BA order, inspect actual survivors, and separate fresh-copy results from warmed scans. A freshly copied tree is **not** a cold filesystem cache. |
| Kalibera & Jones, [Rigorous Benchmarking in Reasonable Time](https://doi.org/10.1145/2555670.2464160) (2013) | Repeated executions and different inputs are distinct sources of variation. | Publish per-seed ratios and observed ranges. Twelve runs on three seeds are not twelve independent project populations; no population confidence interval or universal speedup is claimed. |

For interchange, [ripgrep's JSON printer](https://github.com/BurntSushi/ripgrep/blob/master/crates/printer/src/json.rs) is a closer model than human-readable path quoting: distinguish text from raw names and emit independent records. Purgo uses native-unit arrays for exceptional names rather than base64; they need no new dependency and preserve unpaired Windows surrogates. There is one extra cost on these rare paths: arrays occupy more space on the wire. Scripts must check exit status and the final summary before treating a report as complete.

## Implementation and evaluation

Compared release builds against `b9f4b57` on macOS arm64, APFS, Rust 1.97.1. Ratios below are medians of **paired candidate/baseline times** (lower is better), not ratios of separately computed medians.

| Isolated experiment | Observations | Decision |
|---|---|---|
| Reuse directory metadata in *discovery descent* | Six paired warm scans on the real fixture: **1.009×**. Four generated pairs: scan **0.975×**, clean **0.925×**. | Do not add a special case to the outer walk. It does not address metadata reads for leaves inside candidates. |
| Use macOS `DirEntry::metadata()` in *candidate measurement*; build paths only for descent | Eight warm real-fixture pairs: **0.974×** (319 → 311 ms). Six generated worktree pairs, seeds `263819`, `720457`: scan **0.997×** (0.913–1.074), clean **0.985×** (0.714–1.037). All expected output and survivors matched on the generated workload. | A small real-fixture win, not enough to maintain a divergent traversal yet. Revisit with additional filesystems or evidence of fewer system calls. Retain the single `statx` on Linux. Cross-compilation does not validate NTFS junction behavior. |
| Serialize each JSON line into a reusable buffer before writing | Twelve piped pairs versus direct serialization to the writer: **0.902×** on 6,576 records (0.488–1.486), **0.935×** on the 14-record real scan (0.799–1.334). Output matched. | Retain primarily for one complete serialized record per `write_all`, with no per-record flush or whole-report buffer. The timing ranges span 1; these runs do not establish a general throughput gain. |

**Utility check.** A Python consumer grouped the five-project copy's JSON findings by top-level directory. Four directories had candidates; the nine findings added up to the exact summary of **1,439,353,734 bytes**, with **1,212,107,607** under `flexfloat-rs`. This solves the subtotal use case without guessing which nested manifest “owns” an output. Purgo still retains its normal candidate plan in memory; streaming refers to the output protocol.

**Final acceptance.** Against the original release, three previously reserved hybrid seeds (`67128293`, `57448962`, `89692384`), four pairs each, with worktrees: text scan **0.984×** (0.887–1.088), clean **0.999×** (0.937–1.105). Four additional pairs on fresh disposable copies of the five real projects: scan **1.068×** (0.980–1.417), clean **1.006×** (0.895–1.076). Default text output and surviving trees matched. The slower real-copy scan matters: the reason to ship is the reporting capability, not a claim that the cleaner is faster.

**Code review decisions.** Keep output encoding in `scan/report.rs`. A short-lived walker owns traversal state, Git caches, and the reporter; only the plan reaches cleanup. The enum for a finding determines which JSON fields are possible. Rule signatures, recovery's validate-all-before-moving logic, VCS checks, and worktree revalidation remain separate: merging those paths or storing all precomputed restore destinations would add coupling or allocations without removing a check. Shared-cache garbage collection, age-based trimming, and persistent scan indexes need different ownership or freshness evidence.

## How to decide and keep this current

1. Compare one prototype at a time against the same release with [`tools/bench.py`](../tools/bench.py). Reserve unseen seeds, balance and randomize run order, and include fresh copies of real projects. Report scan and clean separately.
2. On the target OS, verify identical paths, reasons, logical sizes, and surviving contents. Exercise mount/reparse boundaries, unreadable entries, and markers added after preview. A cross-build cannot validate filesystem behavior.
3. If a change lands, update this note with the commit, OS/filesystem, Rust version, measured result, and whether the hypothesis held. Update module rustdoc for changed invariants and the README for changed CLI behavior in the same commit.
