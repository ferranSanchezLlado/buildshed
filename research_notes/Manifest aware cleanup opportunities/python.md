# Python manifest-aware cleanup opportunities

**Decision after the real-tool experiment:** Defer custom Ruff cache cleanup and keep the existing `.ruff_cache` rule. The original proposal below is superseded by the empirical appendix.

## What Python feature is a bounded, worthwhile next implementation?

### Takeaway
Implement opt-in recognition of a project-local Ruff cache override in `pyproject.toml`, `ruff.toml`, or `.ruff.toml`, but only after determining which config is effective and only when `cache-dir` resolves to a strictly project-contained directory. Do not attempt to infer Ruff's complete configuration resolution from marker presence alone; existing `.ruff_cache` recognition already covers the default case. tox already has a strong per-environment signature, while Python packaging `dist/` output has no comparably safe tool-specific signature and should remain a near miss.

### Cited Findings
- Ruff's default cache is `.ruff_cache` in the current project root; `cache-dir` overrides it, `RUFF_CACHE_DIR` overrides the default, and an explicit setting overrides the environment variable. [Ruff settings](https://docs.astral.sh/ruff/settings/)
- Ruff supports `pyproject.toml`, `ruff.toml`, and `.ruff.toml`; closest config wins, settings do not implicitly merge, and same-directory precedence is `.ruff.toml`, then `ruff.toml`, then `pyproject.toml`. [Ruff configuration](https://docs.astral.sh/ruff/configuration/)
- Ruff resolves configured `cache-dir` to an absolute path using its project root; its implementation normalizes the configured path against the project root and its settings fall back to the default cache location. [Ruff configuration source](https://github.com/astral-sh/ruff/blob/main/crates/ruff_workspace/src/configuration.rs); [Ruff settings source](https://github.com/astral-sh/ruff/blob/main/crates/ruff_workspace/src/options.rs)
- Ruff caches live under configured cache directory / Ruff version / cache key, rather than necessarily containing a recognizable cachedir tag. [Ruff cache source](https://github.com/astral-sh/ruff/blob/main/crates/ruff/src/cache.rs)
- Buildshed currently recognizes `.ruff_cache` only when the standard CACHEDIR.TAG signature is present and an adjacent Ruff-compatible config marker exists; this is conservative and already covers the default. [Buildshed `src/rules/python.rs`](../../src/rules/python.rs)
- Buildshed's tox implementation recognizes only one `<project>/.tox/<env>` at a time; it requires `tox.ini`, `pyvenv.cfg`, and a bounded regular `.tox-info.json` whose `ToxEnv.name` matches the directory, type is `VirtualEnvRunner`, and Python executable is a string. [Buildshed `src/rules/python_tools.rs`](../../src/rules/python_tools.rs)
- tox's `.tox-info.json` is actual environment metadata; upstream source documents the tox info/cache system, and upstream issue text supplies a real example with the same nested fields accepted by Buildshed. [tox info source](https://github.com/tox-dev/tox/blob/main/src/tox/tox_env/info.py); [tox issue example](https://github.com/tox-dev/tox/issues/2655)
- Python packaging uses `pyproject.toml` to select among multiple possible build backends/frontends. PyPA documents `python -m build` producing wheel and sdist under `dist/`; the packaging docs do not establish that `dist/` exclusively contains disposable generated output. [PyPA packaging flow](https://packaging.python.org/en/latest/flow/); [PyPA packaging tutorial](https://packaging.python.org/en/latest/tutorials/packaging-projects/)
- Existing local docs describe tox as tested with a real tox environment, while the current Python rules have focused synthetic tests for cache tags and tox metadata. [Buildshed build caches](../../docs/build-caches.md); [Buildshed Python rules](../../src/rules/python.rs)

### Inferences
- Best bounded enhancement: recognize configured Ruff cache locations only for a deliberately narrow TOML subset, with no environment-variable/home expansion, no `extend` chain, no parent-config search outside the identified project, and reject absolute paths or any normalized result outside project root. Project-contained override permits reclaiming common `cache/ruff` locations without exposing home/shared caches to deletion.
- Effective-config precedence must be faithfully handled at least within the project: prefer `.ruff.toml` over `ruff.toml` over `pyproject.toml`; if a supported higher-priority config is present but malformed/unsupported, retain rather than falling through. For nested projects, existing project-boundary protections must be preserved. Ruff can select closest config hierarchically and parent configs/`extend` complicate resolution, so a narrowly scoped implementation should reject configurations with `extend` or multiple nested ownership ambiguity instead of approximating.
- A TOML parser already present in the Rust dependency graph should be checked before implementation; robust TOML parsing is preferable to string matching because valid TOML allows whitespace/comments and `[tool.ruff]` nesting. If adding a parser is expensive, leave this feature deferred rather than accept false positives.
- Output signature should be directory contents plausibly produced by Ruff (version subdirectory and its hash-named cache subtree), plus a non-following directory-chain check; do not require CACHEDIR.TAG because upstream Ruff cache implementation does not establish that marker. Require nonempty recognizable structure, reject symlinks, and reject unrelated top-level files. Confirm actual signature against a real Ruff run before shipping.
- tox is not a new opportunity: this repo already implemented the higher-value selective cleanup behavior, with sibling env preservation. Extend only if a concrete real-world tox layout fails current checks.
- Build frontend output under `dist/` is a near miss: although `build` commonly writes there, that directory can hold intentionally retained release artifacts or unrelated manually produced files; a manifest alone is insufficient ownership evidence. Mark review-only if desired, not auto-clean.

### Gaps
- No real Ruff executable/cache fixture was generated during this research. The precise current cache on-disk filenames and whether the implementation always emits a CACHEDIR.TAG remain unverified here; use a disposable real Ruff run and inspect outputs before proposing signature acceptance.
- The docs confirm override precedence and normalized path behavior, but a full reliable Buildshed implementation must decide how it discovers Ruff's effective nested config and represents relative paths. This research recommends rejecting complex forms, but did not test a parser/design against repository scan boundaries.
- No comparative disk-size/reclamation measurements were collected for Ruff override caches; expected benefit is niche relative to existing default `.ruff_cache` support.

## What precedence, signatures, fixtures, and near misses should acceptance criteria cover?

### Takeaway
Keep current default Ruff and tox behavior unchanged, and gate any Ruff override support on path containment, precedence tests, actual-tool fixture evidence, and end-to-end cleanup safety. Treat environment/global cache configuration, unsupported TOML forms, build distributions, and unverified outputs as retained.

### Cited Findings
- Ruff's effective cache-dir order is config setting over `RUFF_CACHE_DIR` over default `.ruff_cache`; same-directory config-file precedence and closest-file behavior are documented upstream. [Ruff settings](https://docs.astral.sh/ruff/settings/); [Ruff configuration](https://docs.astral.sh/ruff/configuration/)
- Ruff's configuration implementation normalizes configured cache path against project root, and its default setting uses Ruff's cache-dir function. [Ruff configuration source](https://github.com/astral-sh/ruff/blob/main/crates/ruff_workspace/src/configuration.rs)
- Buildshed performs scoped project recognition and has dedicated ecosystem fixture/CLI tests, as shown by current Python rule and ecosystem test organization. [Buildshed Python rule](../../src/rules/python.rs); [Buildshed Python cache tests](../../tests/ecosystems/python_cache.rs); [Buildshed ecosystem tests](../../tests/ecosystems/python_tools.rs)
- The upstream PyPA packaging flow lists multiple backends and frontends, while its tutorial describes `dist/` as the example location for generated wheel and sdist. [PyPA packaging flow](https://packaging.python.org/en/latest/flow/); [PyPA tutorial](https://packaging.python.org/en/latest/tutorials/packaging-projects/)

### Inferences
- Acceptance criteria for a bounded Ruff override feature:
  1. Existing `.ruff_cache` standard-tag recognition and all current tests remain unchanged.
  2. Add fixture from a real pinned Ruff invocation with explicit relative `cache-dir` configured; document Ruff version, config, generated directory tree, and verify a clean/rebuild equivalence by rerunning Ruff.
  3. Recognize only the selected contained project-local location, and only with real Ruff-generated cache structure. Config precedence tests cover all three supported file names in one directory and conflicting values; closest nested config beats parent; unsupported `extend` is a conservative miss.
  4. Reject absolute paths, `..` escape, symlinked path components, malformed TOML, missing setting, empty/non-Ruff directory, and any directory with unrelated payloads. Parent/root scope and nested-project protection remain enforced.
  5. Environment `RUFF_CACHE_DIR` behavior is not guessed: because the cleaner does not inherit the Ruff process environment and environment configuration may point outside the repo, no environment override is considered; explicit config should win over environment per Ruff docs, but accepting an explicit in-project setting is safe only when config was effective.
  6. End-to-end scan/preview/clean fixture removes only the recognized cache; nearby source, configured output outside root, and sibling project data remain. Explain output as “rerun Ruff to recreate its cache.”
- Near-miss tests: `dist/` with `pyproject.toml` (retain); `.ruff_cache` without valid marker (existing behavior retain); custom `cache-dir` outside project (retain); nested `.ruff.toml` overriding parent setting; same-dir precedence; TOML `extend`; CACHEDIR.TAG symlink; path symlink; unrelated files mixed into output.
- Cost/benefit: benefits are modest because default Ruff is covered and overrides are often global/home cache paths; costs include implementing trustworthy TOML/config precedence, nested discovery, path normalization, and maintaining an output signature that may evolve. A practical decision gate is only proceed if a small real fixture demonstrates a common project-local override and the repo already has a suitable TOML parser.

### Gaps
- No statistical prevalence estimate for project-local Ruff `cache-dir` overrides was found; do not claim broad demand without a corpus.
- This research did not verify CACHEDIR.TAG behavior in an actual current Ruff invocation. Do not make that marker part of any new feature's assumptions.

## Empirical appendix: configured Ruff caches

On macOS, pinned Ruff **0.14.14** and **0.17.6** both generated a project-local custom cache. To reproduce in an external disposable directory, create two projects with `sample.py` containing `print("hello")`: one with `[tool.ruff]` followed by `cache-dir = "cache/ruff"` in `pyproject.toml`, the other with only `cache-dir = "cache/ruff"` in `ruff.toml`. From each project, run:

```sh
for version in 0.14.14 0.17.6; do
    uvx --cache-dir ../uv-cache --from "ruff==$version" ruff check .
    uvx --cache-dir ../uv-cache --from "ruff==$version" ruff format --check .
done
find cache/ruff -type f
```

Both versions put the exact bytes `# Automatically created by ruff.\n*\n` in the root `.gitignore` and the 43-byte signature `Signature: 8a477f597d28d172789f06886806bc55` (no trailing newline) in the root `CACHEDIR.TAG`. Each version directory contained one regular file whose name was a decimal `u64` hash of package root and settings. In the two projects, 0.14.14 produced keys `8030550632377661299` (136 bytes) and `2868914398642140345` (131 bytes); 0.17.6 produced `10363398909873963917` (236 bytes) and `3677677686600002993` (228 bytes). Keys vary with the absolute package path and settings.

The markers identify the cache root but say nothing about individual files. Ruff [0.14.14](https://github.com/astral-sh/ruff/blob/0.14.14/crates/ruff/src/cache.rs) writes a private bincode payload with an absolute package root and a map of relative filenames to file key, timestamp, and flags. Ruff [0.17.6](https://github.com/astral-sh/ruff/blob/0.17.6/crates/ruff/src/cache.rs) switched to rkyv, retaining the markers and filename shape. Neither format has a Ruff-specific magic value. Numeric filenames alone cannot distinguish cache payloads from unrelated files.

An unshipped prototype fully checked the verified 0.14.14 payload and required a literal in-scope cache path from the nearest config. In both real projects, its scan and `clean . --candidate cache/ruff/0.14.14` removed only that version directory, preserving both markers, `sample.py`, a manual root file, and the 0.17.6 sibling. Re-running the pinned check and format commands recreated the same key and produced the same results. Manual checks rejected config shadowing, out-of-scope paths, malformed and mixed entries, a foreign embedded package root, and symlinks.

**Recommendation:** Preserve existing `.ruff_cache` behavior and defer custom deletion to a Ruff-owned workflow. Supporting private binary layouts and effective configuration safely carried too much maintenance cost for a prototype limited to one release and configs whose sole Ruff setting was `cache-dir`. Ruff 0.17.6's current `ruff clean` also left the custom path intact in a disposable test, so it is not a verified replacement for custom cache cleanup today.
