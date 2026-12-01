# Cleanup tools and filesystem research

Research snapshot: 2026-12-01, purgo `fbeceab`, Rust 1.97.1. The proposals below are experiments, not implemented features.

## What other tools do well

| Tool | Useful difference | What fits purgo |
|---|---|---|
| [Kondo](https://github.com/tbillington/kondo) (Rust) | Groups cleanup around recognizable projects and their build products. | Try a **per-project preview subtotal**. Check it on mixed-language repositories: each candidate must count once, even when projects nest. |
| [npkill](https://github.com/voidcosmos/npkill/blob/main/docs/json-output.md) (TypeScript) | Offers machine-readable scan results and [profiles with target-specific markers](https://github.com/voidcosmos/npkill/blob/main/docs/profiles.md). | The strongest user-facing candidate is **`scan --json`**: expose candidate kind, logical bytes, path and a stable reason identifier. Specify non-UTF-8 path handling and keep preview output separate from instructions to delete. Test parity with text output. |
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

## How to decide and keep this current

1. Compare one prototype at a time against the same release with [`tools/bench.py`](../tools/bench.py). Reserve unseen seeds, alternate run order, and include fresh copies of real projects. Report scan and clean separately.
2. On the target OS, verify identical paths, reasons, logical sizes, and surviving contents. Exercise mount/reparse boundaries, unreadable entries, and markers added after preview. A cross-build cannot validate filesystem behavior.
3. If a change lands, update this note with the commit, OS/filesystem, Rust version, measured result, and whether the hypothesis held. Update module rustdoc for changed invariants and the README for changed CLI behavior in the same commit.
