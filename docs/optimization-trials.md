# Optimization and refactor trials

Starting point: `82c7c52`, on macOS. Experiments ran in separate worktrees.
Of 15 optimization trials and 14 readability trials, 16 were kept (one
revised at integration) and 13 dropped. Allocation and probe reductions in
the tables are structural unless wall times are given.
Keep a change if it reduces identifiable work or makes the same decisions
easier to inspect. A microbenchmark measures only its fixture; several early
timings also overlapped with builds in other worktrees.

> The tables record the CLI of that time. The `--largest` ranking and the
> grouped previews have since been removed; `buildshed` now prints one full
> preview, largest entries first.

## Tree measurement and candidate routes

| Trial | Decision | Evidence |
|---|---|---|
| Borrow the filename from the path already needed to measure each tree entry | Keep | Avoids requesting a second owned name. On a warm, flat Cargo target with 12,000 files, the median of eight runs went from 70.7 to 57.5 ms, with identical JSON. The timings were noisy. |
| Push validated route components into one growing buffer | Drop | Passed scan, boundary, worktree and selection tests, but complicated leaf detection and changed how the final path is constructed for little demonstrated benefit. |
| Select review filters in a single pass over directory markers | Drop | Flat scan improved slightly; marker-heavy scan went from 68.76 to 69.09 ms and a repeat showed no CPU gain. |
| Defer full path construction and reuse the sorted entry name | Keep | In 16 paired runs, plain clean was faster every time on a standalone fixture of 22,000 ordinary files (4.7% median paired improvement). No whole-repository speed claim. |
| Prepare review options together with filename filters | Keep | Removes a per-file join of optional values. No reliable independent timing improvement. |
| Separate build-file eligibility from reporting | Keep | Mount, signature and Git checks stay in order. All 120 candidate records in the targeted fixture matched byte-for-byte. |

## Compiler output and TypeScript

| Trial | Decision | Evidence |
|---|---|---|
| Read 16-byte Ninja prefixes into a stack array | Drop | Avoided a small allocation but duplicated the read loop and lost the original interrupted-read retry behavior. |
| Classify output names by splitting on their last dot | Drop | An actual `.class` file with a valid header and adjacent `.class.java` was newly classified. Rust's `Path::extension()` intentionally treats that name as having no extension. |
| Extract Make source-prerequisite validation | Keep | Separates matching a Make target from checking its same-stem source, relative path, extension and regular-file evidence. |
| Decode the ELF object type directly in each byte-order arm | Keep | Removes an intermediate boolean without changing the `ET_REL` check. |
| Match Mach-O magic directly against the corresponding object-type bytes | Keep | Compared baseline and candidate JSON across both byte orders, 32/64-bit magic values and object/non-object types. |
| Compare TypeScript source digests without formatting a hex string | Drop | More comparison code for a single small allocation per verified source; no workload-level benefit established. |
| Return early from build-info path resolution when incremental mode is disabled | Drop | Focused tests passed, but the savings did not warrant changing claim handling. |
| Extract a helper for root IDs and ranges | Drop | Tests passed; the helper separated the checks from their only use. |
| Extract TypeScript version validation | Drop | No clearer than the existing local check. |

## Manifest dispatch

| Trial | Decision | Evidence |
|---|---|---|
| Reuse Cargo's positive marker claim within the same dispatch | Keep | Removes a second probe for `.rustc_info.json`, or a repeat walk over profile markers. Cleanup still opens a fresh dispatch. |
| Reuse Composer's positive marker claim within the same dispatch | Keep | Avoids looking up `composer/installed.json` twice per claimed output. |
| Check Parcel and Next cache contents before project markers | Keep | If the cache signature is absent, skip the project-config probes. This reorders checks; it does not eliminate work on every input. |
| Name the Composer vendor-path predicate | Keep | Separates rejection of empty and parent-traversing settings from canonical ownership checks. |
| Extract the Node cache owner into a helper | Revise | A component-aware `ends_with("node_modules/.cache")` and an in-scope parent express the same condition without another helper. |
| Expand Cargo's nonempty-relative-path predicate into an early return | Drop | The original two checks are already legible together. |

## Reports, selection and Git

| Trial | Decision | Evidence |
|---|---|---|
| Hash rather than tree map for directory subtotals | Drop | At 384 buckets, aggregation took 0.64× baseline time; at eight it took 1.60×. Grouped CLI scan was 1.003×. |
| Cache the worst retained rank in `--largest` | Keep | In the ranking loop alone, 0.48× and 0.57× baseline time at limits 1 and 25. Equal ranks still replace their previous row and omitted bytes remain full width. |
| Delegate ranked reporting to its own method | Keep | The format dispatcher no longer implements top-N selection inline. On 3,468 candidates the ranked, grouped and full previews matched the baseline. |
| Separate exact selection validation from matching | Keep | Invalid requests fail before allocating the match set; diagnostics, request order and native-path matching were checked against the baseline. |
| Eliminate temporary Git index lookup allocation | Drop | 200,000 lookups took 129.8 ms vs 63.5 ms before. |
| Return the request buffer across the ignore worker's reply channel | Drop | Avoided one allocation per query but introduced buffer ownership state on both sides of a timed IPC exchange; no demonstrated CLI benefit. |
| Extract bounded NUL-field reader | Keep | Four protocol fields use the same named parser. Malformed and oversized response checks passed. |
| Extract the `GIT_` environment predicate | Drop | No change to policy or performance and the predicate already has one short use next to `env_remove`. |

## Combined verification

The integrated release build (`6d2ba3a`) passed 190 macOS tests, strict Clippy
and formatting. [`tools/bench.py`](../tools/bench.py) compared both release
binaries with `--seed 41 --seed 2027 --rounds 4 --worktrees`. All eight
pairs had identical scan output, deletion reports and surviving trees.

| Command | Median paired time ratio (new / baseline) | Observed range |
|---|---:|---:|
| Scan | 0.994× | 0.884–1.149× |
| Clean | 0.996× | 0.896–1.186× |

These mixed workloads show no consistent overall speedup. The narrower
results above identify where the changes help. Linux and Windows performance
were not measured in this round.

## Git process cost (2026-12-04)

Profiling a real 280k-entry tree on macOS put 63% of scan time in linked
worktree inspection and showed the directory walk at about 4%. Each Git
start cost ~13 ms through the `/usr/bin/git` xcrun shim versus ~6 ms for the
real binary.

| Trial | Decision | Evidence (bench `--seed 17 --seed 41 --rounds 3 --worktrees`; real tree: 3 warm scans) |
|---|---|---|
| Serialize Git spawns behind one lock | Keep | Correctness: without `pipe2`, a concurrent spawn can inherit another command's pipe end, hanging a reader. Prototype hung 40% of test runs without it, 0/15 with it. No timing cost. |
| Run the real Git binary on macOS (`git --exec-path`) | Keep | Bench scan 0.63×, clean 0.70×. Real tree 6.8 → 4.8 s. |
| Reject dirty linked checkouts before sizing them | Keep | Real tree 4.7 → 3.9 s (30 of 31 checkouts were dirty). Every check still runs before eligibility. |
| Inspect worktrees in parallel | Not yet | Real tree −31%, but bench only 0.97× (two worktrees). Adds threading and ordering logic to discovery. |
| Windows sizing from directory records | Drop | `DirEntry::metadata` is free on Windows, but NTFS may update a record's size and time lazily while a file is open, and that time feeds `--older-than`. Unmeasured. |
| Read the Git index with gix | Drop | ~61 crates to replace a few `ls-files` calls. |
| Parallel outer walk | Drop | The walk is ~0.2 s of a 5 s scan. |

Combined: bench scan 0.59×, clean 0.67×; real tree 7.2 → 4.1 s.
