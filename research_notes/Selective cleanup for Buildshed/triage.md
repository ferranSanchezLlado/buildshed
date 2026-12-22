# Disk-usage triage and selective cleanup for Buildshed

## What established disk-usage tools offer, and what Buildshed already does

### Takeaway
Disk-usage tools answer “where is space used?” with whole-tree traversal, size-sorted files/directories, and often allocated-size accounting or interactive browsing. Buildshed instead answers “which recognized outputs are eligible for removal?”; the useful addition is a bridge from its safe candidate preview to a ranked, explicitly selectable cleanup plan—not a generic disk browser.

### Cited Findings
- `dust` presents largest files/directories in a compact tree; supports JSON (`-j`), file-only output, same-filesystem traversal, and apparent-size mode. Its README says it avoids counting hard links multiple times by default (apparent mode differs). [dust README](https://github.com/bootandy/dust/blob/master/README.md)
- `dua` separates aggregate/tree reporting, interactive exploration/deletion, and `clean` discovery. Its clean mode lists disposable project directories without automatic deletion, supports marking candidates, and rechecks selections; candidates must be ignored and contain no tracked files in Git repositories. [dua README](https://github.com/Byron/dua-cli/blob/main/README.md)
- `ncdu` supports export/import of a versioned filesystem inventory; its format distinguishes apparent size (`asize`) from disk-consumed size (`dsize`), carries device/inode and read-error information, and warns that large exports need streaming parsers. [ncdu JSON format](https://dev.yorhel.nl/ncdu/jsonfmt)
- Kondo focuses on recognized project dependency/build artifacts across 20+ project types and has CLI/GUI workflows, but explicitly warns its deletion is essentially `rm -rf` with a prompt. [Kondo README](https://github.com/tbillington/kondo)
- Buildshed currently previews `CANDIDATE`, `WORKTREE`, `PROTECTED`, `REVIEW`, and optional `COMPRESS`; text and versioned JSONL scan output are implemented. JSON records carry paths (losslessly encoded where needed), logical byte counts, hints/reasons, and a final summary. [Buildshed README](../../README.md); [report schema](../../src/scan/report.rs)
- Buildshed documents candidate sizes as logical bytes, not estimated reclaimed disk space; its current report implementation only emits `bytes`, not allocated blocks. [Buildshed CLI](../../src/main.rs); [report schema](../../src/scan/report.rs); [README](../../README.md)

### Inferences
- Buildshed’s highest-value differentiated capability is not “show largest entries” alone: generic tools already do that, and they cannot establish Buildshed’s project-specific deletion eligibility.
- Keep generic inventory and candidate eligibility semantically separate. An inventory may include arbitrary files and directories; its size is not permission to delete.
- The “largest verified candidates” concept is useful only if it preserves existing verification/protection semantics and clearly describes whether nested paths overlap. A parent candidate and child candidate must not inflate reclaimable totals.

### Gaps
- The repo has no configured Git remote in this checkout, so Buildshed claims are linked to local source files rather than a public project URL.
- No comparative performance or accuracy benchmark across these tools was performed.

## Critique: largest candidates, inventory export, and allocated bytes

### Takeaway
Prioritize a ranked candidate-only view with optional bounded selection and a safe recheck at cleanup. Defer a complete filesystem inventory and allocated-byte reporting: they expand scope substantially, and allocated size is platform/filesystem-dependent rather than a reliable promise of reclaimed space.

### Cited Findings
- Existing Buildshed research reports 9 verified candidates totaling 1,439,353,734 logical bytes in one five-project copy, with nested candidate accounting called out as a concern; the candidate plan is held in memory while JSONL output streams. [Buildshed cleanup-tool research](../../docs/cleanup-tool-research.md)
- Buildshed’s summary uses `u128` for total logical bytes, while each candidate record uses `u64`; the final report explicitly labels totals logical bytes. [report schema](../../src/scan/report.rs); [CLI docs](../../src/main.rs)
- `ncdu` defines allocated disk size using `st_blocks * S_BLKSIZE`; it records device/inode and read errors in its inventory, and its own format documentation notes potentially large exports. [ncdu JSON format](https://dev.yorhel.nl/ncdu/jsonfmt)
- `dust` documents hard-link accounting differences between default and apparent-size modes; `dua` exposes APFS clone deduplication as opt-in due to extra traversal metadata cost and says partial shared blocks are not deduplicated. [dust README](https://github.com/bootandy/dust/blob/master/README.md); [dua README](https://github.com/Byron/dua-cli/blob/main/README.md)

### Inferences
- Ranked candidates should sort by measured candidate subtree bytes, but emit/select only top-level non-overlapping deletion roots by default; otherwise nested eligible paths can double-count bytes and a child selection can be misleading if deleting its parent already removes it.
- A “largest verified candidates” report must say “largest recognized eligible outputs,” not “largest disk users”; it excludes arbitrary large files, shared package stores, protected paths, and content Buildshed does not recognize.
- A full inventory export can be useful to downstream dashboards, but it requires a distinct schema for ordinary entries, symlinks, errors, mount boundaries, hard links and native paths. Reusing the candidate JSONL would blur safety meanings. Streaming matters for huge trees.
- Allocated bytes are a valuable diagnostic signal, but cannot be translated directly into reclaimed bytes where hard links, sparse/compressed files, APFS clones, metadata, or filesystem block accounting intervene. Report separately and label as an estimate; do not make cleanup selection depend on it.

### Gaps
- Repository code inspected here does not establish a portable cross-platform implementation or semantics for allocated-byte counts. Confirm available platform APIs/filesystem behavior before promising this field.
- No user evidence was available on whether users primarily need ranked cleanup selection, general inventory export, or actual space-reclaimed estimates.

## Recommended implementable feature and validation

### Takeaway
Implement `buildshed scan --largest N` (candidate-only ranking) plus matching `buildshed clean --largest N` semantics that rescan and revalidate before deletion. This turns the existing verified preview into a practical space-triage workflow with bounded scope; do not add arbitrary-file inventory or allocated bytes in the same feature.

### Cited Findings
- Buildshed already has a scan plan, candidate byte measurements, text/JSONL reporters and a clean path that rescans before deletion; `clean` is documented as rechecking candidates. [Buildshed README](../../README.md); [scan/report](../../src/scan/report.rs); [CLI](../../src/main.rs)
- `dua clean` is precedent for largest-first candidate presentation, explicit marking, and rechecking before deletion; nothing is deleted automatically during discovery. [dua README](https://github.com/Byron/dua-cli/blob/main/README.md)
- Buildshed’s existing research specifically identifies nested-candidate double-counting as a reporting concern. [cleanup-tool research](../../docs/cleanup-tool-research.md)

### Inferences
- Proposed behavior: rank eligible artifact/worktree candidates by measured logical bytes, largest first; select up to N non-overlapping roots; show omitted count/bytes and make the scope explicit. `scan --json` should retain the full stable event stream unless a documented filter flag is requested, so scripts do not silently lose records. For `clean --largest N`, apply the limit only after a fresh scan and current safety checks; do not treat a prior preview as authorization.
- Drawbacks/limits: logical size is not reclaimed disk space; “largest” excludes non-candidates; N can omit many small outputs; deterministic tie-breaks are needed; overlapping candidates require explicit root normalization; worktrees have different deletion consequences from generated artifacts. A separate generic inventory feature would still be needed to find unknown large files.
- Tests: (1) synthetic tree with nested candidates proves byte totals and top-N deletion roots do not double-count; (2) deterministic ties; N=0, N larger than count, empty scan; (3) text and JSON output ordering/summary and unchanged full output when no filter requested; (4) candidate becoming protected/modified between preview and clean is preserved by rescan; (5) worktree and artifact candidates both rank correctly and worktree branches remain; (6) native path edge cases and unreadable entries retain existing behavior; (7) integration test verifies only selected roots are removed and omitted candidates survive.
- Keep the feature candidate-focused and avoid `--largest` changing default cleanup behavior. If later adding inventory export, use a separate command/schema with explicit logical-vs-allocated fields and incomplete-scan/read-error signaling.

### Gaps
- The precise UX choice—top-level non-overlapping roots versus a hierarchy that lets users choose nested candidates—needs product confirmation. The recommendation favors simple safe roots for an initial implementable feature.
- External claims are based on current upstream README/spec pages; pin versions/commits if this note is used as a formal compatibility requirement.
