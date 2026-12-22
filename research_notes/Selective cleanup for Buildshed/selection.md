# Selective cleanup controls

## What peer tools offer

### Takeaway

Peers let users narrow the cleanup set by interactive selection, explicit target/type, age, or size budget. Buildshed already provides read-only `scan` plus a separately invoked `clean` that rescans and revalidates; the clearest gap is a user-controlled filter on the clean operation, not a second preview mode.

### Cited Findings

- Kondo is prompt-driven and accepts multiple project paths; `--older` filters projects by modification age. Its README warns that it is effectively `rm -rf` with a prompt. [Kondo README](https://github.com/tbillington/kondo)
- npkill's TUI supports per-item selection, multi-select, range selection, and select-all; its CLI also supports explicit targets/profiles, age filtering, and `--dry-run`. Its docs caution that discovery is convention-based and users decide safety. [npkill README: usage](https://github.com/voidcosmos/npkill#usage) · [options](https://github.com/voidcosmos/npkill#options)
- cargo-sweep supports `--dry-run`, age/toolchain filters, and `--maxsize` to trim a Rust target directory to a size ceiling. Its own README currently marks the project unmaintained. [cargo-sweep README](https://github.com/holmgr/cargo-sweep)
- Buildshed currently defaults to preview; `clean` rescans then deletes all eligible candidates. `--large-mib` controls large-file review/compression eligibility, and age controls linked worktrees only. Candidate output reports logical bytes, and deletion revalidates each candidate. [Buildshed CLI](../../src/main.rs) · [scan planner](../../src/scan.rs) · [clean revalidation](../../src/scan/clean.rs)

### Inferences

- **Candidate-only minimum size is a poor first control.** Buildshed candidate sizes are directory-tree logical bytes, and a threshold can unexpectedly exclude many small-but-important cleanup opportunities. It also must not be conflated with `--large-mib`, which is for regular-file review/compression, not candidate deletion.
- **Opt-in selection is the most valuable implementable change**, if defined as deterministic CLI filtering rather than a new interactive TUI: for example `clean --candidate PATH` to clean only an explicitly named candidate found by the rescan. Existing scan/revalidation machinery can remain authoritative; paths must be interpreted relative to the scan root, with exact candidate matching (not arbitrary recursive path deletion).
- **Dry-run grouping is lower value / partly redundant.** `scan` already previews without deleting, and JSON Lines records candidate type, path and bytes. Grouping and summing are readily done by consumers; adding another dry-run pathway risks ambiguity about whether it uses a fresh plan or the prior preview.
- A `--maxsize`-style target is useful but more complex: define whether it deletes smallest, oldest, or traversal-order candidates, how nested candidates are accounted, and whether an overshoot is acceptable. No policy is implied by total bytes alone.

### Gaps

- Peer docs establish features, not comparative user demand or safety outcomes.
- An exact path-selection flag requires CLI design review (repeatable paths vs list file); no existing Buildshed interface selects candidates today.

## Recommendation

### Takeaway

Implement a repeatable, opt-in `clean --candidate <PATH>` allowlist first, rather than minimum-size filtering, UI selection, or grouped dry-run. Preserve the default behavior of cleaning all newly rescanned eligible candidates when the flag is absent.

### Cited Findings

- Buildshed's scan reports candidate paths and clean rescans; `Plan::delete` revalidates identity, route, markers and Git state immediately before deletion. [Buildshed CLI](../../src/main.rs) · [clean](../../src/scan/clean.rs)
- Existing JSON Lines output is versioned and carries type/path/bytes, enabling external selection workflows but not currently feeding a selection into `clean`. [Buildshed report schema](../../src/scan/report.rs)

### Inferences

- **Semantics:** `--candidate PATH` may be repeated; paths are relative to the canonical scan root (document absolute-path behavior explicitly, preferably reject absolute paths); require exact equality with a candidate discovered on this rescan. Ignore or error on unmatched selections? Prefer error before any deletion, to avoid typo-induced partial clean. Filter directories, generated files and worktrees as deletion candidates; compression stays opt-in and separate. Without flags, retain current all-eligible behavior.
- **Risk:** users may mistake `--candidate` for authorization of arbitrary paths. It must only select scanner-verified candidates, retain all existing per-item revalidation, and never broaden scope. Partial deletion can still occur if a later candidate fails; preflight unmatched selections before starting mutations.
- **Tests:** (1) selected candidate removed, unselected sibling preserved; (2) multiple selections; (3) unknown/non-candidate path fails before any deletion; (4) absolute/out-of-root and `..` paths rejected; (5) selected item changing identity or gaining `.buildshedkeep` still fails revalidation; (6) default clean remains unchanged; (7) files/worktrees are selectable by exact reported path; (8) compression candidates are not silently enabled by this flag.
- This is a practical CLI “selection” primitive with no TUI dependency and can compose with existing `scan --json`; it avoids an unstable saved-plan/TOCTOU workflow by resolving selection against the fresh scan.

### Gaps

- Whether selection should accept only repeated paths or also a JSON/path-list input is a product choice; start with repeated paths for the smallest surface.
