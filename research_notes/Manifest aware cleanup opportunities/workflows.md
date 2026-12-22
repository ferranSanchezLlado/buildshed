# Manifest-aware cleanup opportunities and workflows

## What useful CLI feature is not already shipped?

### Takeaway

Recommend a read-only `buildshed --by-project` (or `buildshed --summary`) view that groups eligible candidates by discovered project and shows candidate count plus logical bytes, with deterministic project ordering. The repo already ships full scan/JSONL, `--largest N`, exact fresh-scan `clean --candidate PATH`, tool-specific manifest/evidence recognizers, and worktree protections; this is a compact summary over existing findings, not another cleanup authority or generic disk analyzer.

### Cited Findings
- README documents `buildshed [DIR]` preview, `clean`, largest eligible outputs, exact-path candidate selection, JSONL, build artifact families, and distinguishes logical bytes from space reclaimed. [Buildshed README](../../README.md)
- The CLI currently has full or largest candidate preview and exact candidate clean selection; there is no grouping/summary switch. [Buildshed CLI](../../src/cli.rs)
- JSONL report output already streams candidate records, logical bytes, status/reason and summary, making an aggregate view derivable from existing plan data without new filesystem traversal. [Buildshed report implementation](../../src/scan/report.rs)
- Current research notes a Python consumer can group 9 findings under 4 top-level directories and that nested candidates require care to avoid double counting. [Cleanup-tool research](../../docs/cleanup-tool-research.md)
- Kondo describes project-oriented cleaning across 20+ project types and cites backup preparation and trying many projects as core use cases. This supports a per-project mental model, although Kondo's documented CLI is broader and can remove by prompts. [Kondo upstream README](https://github.com/tbillington/kondo)
- BleachBit exposes explicit named cleaner options; the same options can be used for `--preview` then `--clean`, a useful precedent for keeping selection and action separate. [BleachBit CLI docs](https://docs.bleachbit.org/doc/command-line-interface.html)
- Git `clean` supports dry-run, explicit pathspec, and interactive number selection, but applies to Git-untracked files rather than manifest-verified build outputs. [git-clean manual](https://git-scm.com/docs/git-clean)
- npm advises `npm cache verify` for integrity/garbage collection and says clearing the cache is typically unnecessary; cache-specific tools should own opaque shared cache semantics rather than a project-root cleaner guessing. [npm cache docs](https://docs.npmjs.com/cli/v11/commands/npm-cache)
- ncdu supports export/import of a filesystem tree and explicitly distinguishes apparent size from disk usage; its manual notes hard-link accounting caveats. A generic disk browser/space estimator is a different and more complex product than Buildshed's manifest-backed output report. [ncdu 2.9 manual](https://dev.yorhel.nl/ncdu/man)
- Go example Duster advertises separate scan, clean, analyze, category and TUI workflows; its project README is evidence of a competing category-summary approach, not evidence that Buildshed should adopt its broader scope. [Duster README](https://github.com/ericzakariasson/duster)
- Kondo's upstream README lists Zig among supported project types, while Buildshed's build cache guide documents a specific Zig signature and keeps installed `zig-out/` binaries. This illustrates the value of manifest/evidence gates over name-only deletion across language ecosystems. [Kondo README](https://github.com/tbillington/kondo); [Buildshed build cache guide](../../docs/build-caches.md)

### Inferences
- Invocation proposal: `buildshed ~/projects --by-project` prints a compact table like `PROJECT  CANDIDATES  LOGICAL BYTES`, plus total; keep default scan output unchanged. Optionally add `--json` summary records only if schema/version implications are clear; simplest first version is human-readable, read-only.
- Define project grouping as nearest recognized project root/manifest already associated with the candidate; worktrees can use their checkout root. Unknown roots fall into an explicit `unassigned` bucket. Avoid treating every directory as a project.
- Aggregate only the existing eligible removal candidates; do not include REVIEW/PROTECTED records in deletion totals. Keep this explicit in headings and documentation.
- Nested candidate totals must count each on-disk logical byte once at the project subtotal level, or clearly state candidate-by-candidate sum can overlap. Acceptance test should include nested candidates and deterministic ordering/ties.
- Practical acceptance criteria: (1) multi-project fixture yields stable per-project count and bytes, including empty and one-project cases; (2) nested candidates do not inflate aggregate project bytes; (3) project ordering is deterministic; (4) full scan and `--largest` behavior/output stay unchanged absent the flag; (5) summary is read-only and `clean` remains fresh-scan/revalidation based; (6) logical bytes are labeled and no reclaimed-space promise is made; (7) test recognized candidates across at least two ecosystems (e.g. Cargo + npm) and a worktree.
- Why valuable: archive/backup users decide which projects to retain, while multi-project developers need to identify the project responsible for most rebuildable output. This supplies that decision context without introducing TUI dependencies, stored plans, arbitrary path deletion, or another traversal.
- Relative implementation complexity is low if the scan plan already retains candidate/project root relationships; if not, carrying the root through a recognizer result is still narrower than adding filesystem-wide aggregation. Inspect exact plan structures before committing to estimate.
- Comparison across implementations: Python/BleachBit's named cleaners demonstrate configurable preview/action parity; TypeScript/npm's cache API warns that opaque shared caches need their owning package manager; Git/C's `git clean` offers pathspec and interactive selection but has weaker ecosystem semantics; Zig/C ncdu optimizes broad tree navigation/export and filesystem accounting; Rust Kondo and Go Duster use project/category summaries. Buildshed should borrow the summary workflow while retaining its evidence-bound candidate set.

### Gaps
- No user research in the repository establishes whether users prefer per-project subtotals over project selection, but this summary is non-destructive and complements existing exact candidate selection.
- The suggested summary depends on reliable association of every candidate with a project root; inspect the scan planner before promising universal project attribution.
- Duster is a small third-party project and its README is not an independent usability evaluation; the comparison is limited to shipped/documented command surface.

## What should be explicitly deferred?

### Takeaway

Defer generic inventory, allocated/reclaimed-byte estimates, age-based project pruning, custom arbitrary paths, persistent/saved plans, and an interactive TUI. These either overlap mature disk tools or weaken the manifest-backed safety model and entail extra policy, state, filesystem, or UI complexity.

### Cited Findings
- Buildshed documents candidate sizes as logical bytes and says they are not estimates of disk space reclaimed. [Buildshed README](../../README.md)
- ncdu offers apparent-size versus disk-usage modes and documents that hard links affect accounting; a universal reclaimed-byte promise is not a simple sum. [ncdu manual](https://dev.yorhel.nl/ncdu/man)
- npm's cache is content-addressable, integrity-checked and self-healing; its docs state that clearing is generally unnecessary and cache manipulation belongs to npm. [npm cache docs](https://docs.npmjs.com/cli/v11/commands/npm-cache)
- Buildshed's design notes state shared-cache GC, age trimming and persistent indexes need ownership/freshness evidence, and scan observation is not authorization due to TOCTOU. [Cleanup-tool research](../../docs/cleanup-tool-research.md)
- Git's interactive/pathspec clean operates within Git's own tracked/untracked semantics and requires force for deletion; it is not a substitute for cross-ecosystem manifest evidence. [git-clean manual](https://git-scm.com/docs/git-clean)
- ncdu disables delete/refresh/shell features when browsing imported exports because the export may not represent the live filesystem. This supports avoiding saved scan plans as deletion authorization. [ncdu manual](https://dev.yorhel.nl/ncdu/man)

### Inferences
- Do not use modification age alone to delete project output: active projects can have old generated files and build activity can change eligibility between scan and clean.
- Avoid arbitrary custom paths/categories in initial feature work; those would bypass the recognizers and validation that define Buildshed's value.
- Don't add a TUI merely to provide grouping. A deterministic summary and existing exact candidate flag make selection scriptable with materially less dependency and interaction complexity.

### Gaps
- No benchmark was run for aggregate rendering or actual user workflow; implementation effort is inferred from current plan/report architecture and should be validated during implementation.
