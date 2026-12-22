# Manifest-aware web cleanup opportunities

## What manifest-driven opportunities and hazards are evidenced?

### Takeaway
Buildshed already has a narrow, evidence-based web recognizer pattern: Vite and selected `node_modules/.cache` tools require both conventional cache locations and package-dependency evidence; TypeScript build-info is checked as an individual file. The clearest incremental opportunity is Angular's workspace-configured persistent disk cache, but its directory is configurable and no stable on-disk signature is documented, so recognition should not become blanket `.angular`/`dist` deletion.

### Cited Findings
- Buildshed's Node rules identify Vite's `node_modules/.vite/deps` only when `_metadata.json` exists and the nearest project `package.json` directly declares `vite`; other tool caches likewise require an exact dependency key. `Match::cache` permits manifests inside disposable installed/cache contents, whereas `Match::build` protects nested project manifests. [Buildshed node rules](../../src/rules/node.rs); [rule policy](../../src/rules/mod.rs)
- Existing integration coverage demonstrates deleting just Vite's `deps` subtree while preserving a neighboring file in `.vite` and retaining `node_modules`; it also exercises the webpack signature. [Buildshed scan tests](../../src/scan/tests.rs)
- Vite's current docs explicitly say its file-system cache is `node_modules/.vite`, is used for dependency pre-bundling, and can be manually deleted to force rebuilding. Cache invalidation depends on lockfile contents, patches mtime, relevant Vite config, and `NODE_ENV`. [Vite dependency pre-bundling](https://vite.dev/guide/dep-pre-bundling.html)
- Angular CLI documents persistent disk cache as enabled for local environments by default, with `.angular/cache` as default base path; `cli.cache.path` may change it (example `.cache/ng`) and `cli.cache.environment` affects enablement. [Angular CLI cache docs](https://angular.dev/cli/cache); [workspace configuration](https://angular.dev/reference/configs/workspace-config#cache-options)
- TypeScript documents several default `.tsbuildinfo` paths dependent on `outFile`, `rootDir`, `outDir`, and config filename; `tsBuildInfoFile` explicitly overrides them. [TypeScript `tsBuildInfoFile`](https://www.typescriptlang.org/tsconfig/tsBuildInfoFile.html)
- Buildshed currently accepts only a regular JSON config adjacent to the `.tsbuildinfo`, requires `incremental` or `composite`, rejects explicit `tsBuildInfoFile`, expects TypeScript 5 metadata, and validates a recorded local root-source SHA-256. It treats this as an individual build-file candidate, not an enclosing directory. [Buildshed TypeScript signature](../../src/scan/typescript.rs); [build-file dispatch](../../src/scan/build_files.rs)
- Nuxt documents experimental `buildCache` as disabled by default; it caches build artifacts from configuration/source hashes, and says only files within `srcDir` and `serverDir` apply to Vue/Nitro portions. This is not a generally enabled, universal cache signature. [Nuxt experimental buildCache](https://nuxt.com/docs/4.x/guide/going-further/experimental-features#buildcache)
- Buildshed's coverage notes explicitly say to preserve application/data artifacts and skip alternate/manual layouts without relevant fingerprints. [Buildshed web coverage](../../docs/web-library-coverage.md)

### Inferences
- Angular cache is a plausible project-local feature but a weak deletion candidate for current automatic cleanup: `.angular/cache` alone is not unique proof, configuration can relocate the path, and the docs do not provide a stable file marker. A future narrow recognizer should require workspace `angular.json` plus corroborating CLI cache configuration/default and a structural signature verified against real Angular CLI output; arbitrary `.angular` content must remain protected.
- Nuxt `.nuxt` is generated framework state, but it contains generated source/configuration used by the app and has a configurable build directory. Treating it like an opaque cache risks removing authored or relied-on files; evidence here supports deferral rather than an unqualified rule.
- The smallest useful scope now is a correctness refinement to TypeScript `.tsbuildinfo`: continue accepting the well-evidenced adjacent default-path case, but document and test that non-adjacent defaults and explicit `tsBuildInfoFile` are deliberately out of scope unless config resolution/path derivation is implemented. An adjacent follow-up is support for TS config JSONC / `extends`, but it adds parser and precedence complexity.

## What are the signatures, precedence hazards, testability, and realistic fixtures?

### Takeaway
Prefer exact default paths plus positive tool fingerprints and narrowly scoped candidates; project configuration is often compositional or user-overridable, so parsing a manifest naively can create false ownership. Temporary-tree fixtures are excellent for positive/negative rule tests, but realistic framework cache snapshots should be captured from actual tool versions before authorizing deletion.

### Cited Findings
- Angular's cache location is a configurable workspace value, and environment policy may disable its use. A fixed `.angular/cache` rule therefore misses custom locations and may identify a directory not serving as the CLI cache. [Angular cache docs](https://angular.dev/cli/cache)
- Vite's documented cache path is conventional and has an internal `_metadata.json` marker used by Buildshed; Vite's configurable `cacheDir` is described in the config reference. [Vite cache docs](https://vite.dev/guide/dep-pre-bundling.html); [Vite `cacheDir`](https://vite.dev/config/shared-options.html#cachedir)
- TypeScript's documented defaults are not always adjacent to the config. In particular `outDir` changes the output location, `rootDir` plus `outDir` derives a relative config path, `outFile` changes the suffix base, and explicit `tsBuildInfoFile` controls the location. [TypeScript `tsBuildInfoFile`](https://www.typescriptlang.org/tsconfig/tsBuildInfoFile.html)
- Buildshed rule dispatch is ordered: a match/error ends dispatch, and a terminal marker claim prevents later recognizers from taking over. This makes signatures with overlapping directory names sensitive to registration order and terminal-claim semantics. [Buildshed rule dispatch](../../src/rules/mod.rs)
- Buildshed uses no-follow regular-file/path checks for evidence and cleanup still runs Git protection, boundaries, and fresh artifact revalidation. [Buildshed evidence helpers](../../src/rules/mod.rs); [removal validation](../../src/removal.rs)
- Existing tests use `tempfile` directories, create manifests and marker trees, assert exact candidates, then clean and check surviving neighboring data. TypeScript has a dedicated integration suite. [Buildshed scan tests](../../src/scan/tests.rs); [TypeScript tests](../../tests/ecosystems/typescript.rs)

### Inferences
- For any new frontend rule, tests should include: valid manifest/config and full fingerprint; missing config; malformed config; wrong dependency/tool; custom output path; marker symlink; nested project manifest protection; unrelated authored files adjacent to candidate; and deletion revalidation after the marker/config changes.
- Keep candidates scoped to the smallest disposable leaf (as Vite `deps` does), not top-level `dist`, `build`, `.angular`, or `.nuxt`. Frontend distribution folders commonly contain intentional static deliverables, and Buildshed's own benchmark intentionally preserves a generic `dist/fixture.txt`.
- Config precedence matters: Angular `angular.json` governs cache path/environment; Vite config can set `cacheDir`; TypeScript config options and inheritance affect build-info path. Avoid guessing by reading only one nearby config file unless the implementation explicitly supports composition and documents limits.
- Before recognizing Angular or Nuxt caches, obtain a small fixture by invoking a pinned CLI in a disposable project and record tool version, config, relative tree, and whether authored/generated files coexist. No such realistic Angular/Nuxt fixture was found in the repository; current realistic JS cache evidence is Vite, while the repository's web tests use hand-constructed marker trees.

### Gaps
- No primary documentation found that specifies a stable Angular `.angular/cache` internal marker layout or guarantees all contents are reconstructible without user state; this prevents proposing a safe marker-only auto-delete signature.
- This review did not establish the full Nuxt `buildDir` configuration resolution or a stable on-disk signature for experimental build-cache tarballs; avoid treating `.nuxt` as disposable based on the cache feature alone.
- Buildshed's TypeScript tests were located but not read in full, so exact fixture matrix and supported-version coverage should be checked before changing that implementation.

## What smallest useful scope and acceptance criteria should be recommended?

### Takeaway
Recommend no broad output-directory cleanup. Ship either documentation/test coverage around TypeScript's intentionally narrow current signature, or a separately scoped Angular cache investigation that does not authorize removal until a stable real-world fingerprint is proven.

### Cited Findings
- Buildshed's architecture requires a tool-specific match and then applies independent manifest, VCS, boundary, and removal checks; broad names alone do not authorize cleanup. [Rule architecture](../../src/rules/mod.rs); [removal checks](../../src/removal.rs)
- Angular's cache path is configurable, while Vite already has a concrete conventional path and marker with framework documentation backing. [Angular cache docs](https://angular.dev/cli/cache); [Vite cache docs](https://vite.dev/guide/dep-pre-bundling.html)
- TypeScript's build-info output path depends on multiple compiler options, whereas current Buildshed explicitly limits itself to adjacent default-path state. [TypeScript docs](https://www.typescriptlang.org/tsconfig/tsBuildInfoFile.html); [Buildshed implementation](../../src/scan/typescript.rs)

### Inferences
- Smallest immediate scope: add tests/docs asserting TypeScript's fail-closed behavior for `tsBuildInfoFile`, non-TS5 or malformed metadata, no matching source hash, and custom `outDir`/`rootDir` layouts; do not broaden cleanup to those derived locations yet.
- Acceptance criteria for that scope: (1) recognized candidate only for currently supported adjacent default case; (2) custom path and unsupported layout remain untouched/review-only; (3) source-hash mismatch and malformed/oversized/symlink evidence fail closed; (4) scan reports the individual `.tsbuildinfo` file, not its containing directory; (5) clean revalidation preserves it if evidence changes; (6) test tree includes an authored nearby `dist`/build artifact that survives.
- If Angular gets a later prototype: only match a leaf with verified CLI-generated structure under the configured workspace cache path; honor custom `cli.cache.path` and disabled policy, reject symlinked evidence, preserve sibling/user files, and demonstrate scan+clean with pinned real Angular CLI fixtures across at least default and custom path configurations. If no stable signature exists, leave it review-only or recommend `ng cache clean` rather than auto-delete.

### Gaps
- No run of Angular/Nuxt CLI was performed in this research; fixture availability and cross-version stability remain unverified.

## Follow-up empirical TypeScript 5.9.3 fixture

### Takeaway
A disposable npm-packed TypeScript 5.9.3 fixture confirms build-info is JSON with one-based `root` IDs (including compressed `[first,last]` ranges), root-source paths interpreted relative to the build-info file's directory, and per-source content hashes in `fileInfos`. It also demonstrates a real false positive in the current adjacent-default heuristic: after adding `outDir`, TypeScript emits the new default build-info under that directory but leaves the former adjacent build-info in place, which still matches the source hash and current Buildshed rule.

### Cited Findings
- Empirical setup: `npm pack typescript@5.9.3`, then `npm install --ignore-scripts --no-audit --no-fund --no-save ./typescript-5.9.3.tgz` in a `mktemp` directory under the approved `/private/var/folders/.../T` location. No repository dependencies or files were changed. Runtime reported TypeScript `5.9.3`.
- A config with `incremental: true`, `rootDir: "."`, `outDir: "out"`, and `tsBuildInfoFile: "state/default-custom.tsbuildinfo"` emitted `state/default-custom.tsbuildinfo`. Metadata top-level keys included `fileNames`, `fileInfos`, `root`, `options`, and `version`; `version` was `5.9.3`, `root` was `[8]`, and the root name was `../src/root.ts`. `options.tsBuildInfoFile` was `"./default-custom.tsbuildinfo"`—relative to the metadata file's directory—while file names were likewise relative to that directory.
- A nested `nested/tsconfig.json` configured with `tsBuildInfoFile: "../state/nested-project.tsbuildinfo"` emitted at the root-level `state/nested-project.tsbuildinfo`. Its root entry was `[8]`, root source path `../nested/src/nested.ts`, and metadata `options.tsBuildInfoFile` was `"./nested-project.tsbuildinfo"`. This confirms that `options.tsBuildInfoFile` in the emitted metadata is normalized relative to the build-info file, not a verbatim copy of the config literal.
- With three included root files, TypeScript emitted `root: [[8,10]]`, with corresponding file names `../stale-src/a.ts`, `../stale-src/b.ts`, and `../stale-src/main.ts` in order. The root range's endpoints are inclusive; existing Buildshed logic takes the first ID, which points at one root source.
- Root source `fileInfos` contained SHA-256-looking 64-character hex `version` values (e.g. `87646075...d2553c` for the text root); library entries were objects with `affectsGlobalScope`, and composite project root metadata also had `signature`. This matches the current parser's accepted object `version` and string-hash variants for root verification, but proves the full metadata shape varies with compiler options.
- Stale-default reproduction: first compiled `stale-tsconfig.json` with `incremental: true` and no `outDir`, yielding adjacent `stale-tsconfig.tsbuildinfo`; then added `outDir: "stale-out"` and reran `tsc`. The old adjacent file remained, and a new `stale-out/stale-tsconfig.tsbuildinfo` appeared. The old file's root path `./stale-src/main.ts` and source hash still match the on-disk source. Current `typescript::matches` reads adjacent `stale-tsconfig.json`, verifies incremental=true, does not account for `outDir`, then accepts the matching source hash; therefore Buildshed can currently delete this stale adjacent candidate even though it is no longer the configured default path.
- TypeScript documents the effective default build-info location as dependent on `outFile`, `rootDir`+`outDir`, `outDir`, or config name; an explicit `tsBuildInfoFile` overrides this. [TypeScript `tsBuildInfoFile` documentation](https://www.typescriptlang.org/tsconfig/tsBuildInfoFile.html)
- The package used was the published `typescript@5.9.3` npm tarball; registry metadata is available at [npm](https://registry.npmjs.org/typescript/5.9.3). The command and output were obtained in the temporary fixture described above.

### Inferences
- The current source-hash validation proves a root source still has matching bytes, not that the build-info file is currently configured/owned by that config. It cannot alone distinguish stale formerly-default output from active output.
- A focused explicit-path feature can be considerably safer than implementing all TypeScript default-path precedence: for a candidate, find the nearest in-scope `tsconfig.json`; parse strict JSON only; reject `extends`; require `incremental` or `composite`; require a literal string `compilerOptions.tsBuildInfoFile`; validate it as a normal relative path; resolve relative to the config directory as confirmed by emitted default/custom placement; require its normalized target to equal the candidate; then apply the existing metadata/source-hash checks. Explicit opt-in literal location avoids guessing effective defaults.
- Strict config parsing should be bounded, regular-file/no-follow, and fail closed. Reject absolute paths, `..` traversal that escapes scope, empty/dot-only values, and any path with non-normal components or symlinked components. If a valid path traverses directories, resolve only within active scan scope and use existing boundary/symlink safeguards.
- “Nearest” config and exact target matching prevent a parent config from claiming unrelated nested build-info and avoid deleting sibling state. However TypeScript can use multiple configs in a project; do not allow one candidate to match arbitrary ancestor configs when a closer config exists.
- Under the proposed explicit-only feature, keep current no-explicit-path default behavior only if effective defaults are computed and compared; otherwise its observed `outDir` stale-file case should fail closed. A narrower robust first version could recognize only explicitly configured literal paths and disable the adjacent-default heuristic, with tests documenting lost default-path coverage as an intentional safety trade-off.

### Gaps
- The experiment did not exhaustively vary compiler versions, path casing, Windows separators, `outFile`, `rootDir`/`outDir` combinations, project references, or compiler CLI current-working-directory behavior. The result supports the tested TypeScript 5.9.3 layouts only.
- The fixture output supports config-directory-relative resolution for the tested `tsBuildInfoFile` values; further upstream source-level confirmation and Windows-native tests are advisable before shipping path normalization semantics.

## Proposed focused feature and acceptance cases

### Takeaway
Do not implement yet. Before implementation, agree whether support for default-path build-info must be retained: a literal-config-only recognition rule is straightforward and fail-closed, but it does not solve recognition of default `tsconfig.tsbuildinfo` unless default precedence is separately validated.

### Cited Findings
- Current code rejects all explicit `tsBuildInfoFile` values and accepts adjacent default candidates without verifying effective output-path precedence. [Buildshed TypeScript signature](../../src/scan/typescript.rs)
- The real TypeScript 5.9.3 fixture left an adjacent build-info file behind after `outDir` changed the effective default; current metadata's matching root hash remains valid. (Reproduction evidence above.)
- TypeScript's documented defaults have distinct `outFile`, `rootDir`/`outDir`, `outDir`, and config-name branches. [TypeScript documentation](https://www.typescriptlang.org/tsconfig/tsBuildInfoFile.html)

### Inferences
- Proposed narrow feature: nearest in-scope `tsconfig.json`, strict JSON (comments/trailing commas not accepted), no `extends`, literal normal relative `tsBuildInfoFile` only, resolve relative to config directory, match candidate exactly, require incremental/composite and existing supported metadata/root-source evidence. Preserve neighboring files and report/delete only the exact `.tsbuildinfo` file.
- Positive cases: explicit adjacent literal path; explicit nested relative path; config located above candidate; `incremental` and separately `composite`; valid root hash. Verify the fixture's config/candidate relative pairing and scan result.
- Negative cases: omitted `tsBuildInfoFile` (unless effective default support explicitly retained); `extends`; malformed JSON, JSONC comments/trailing comma; non-string, absolute, empty, `.` or escaping `..` value; symlink config or path component; missing config; parent config with a nearer config mismatch; path points at sibling build-info rather than candidate; malformed/oversized build-info; stale source hash; candidate outside scan scope.
- Retention/isolation: candidate directory contains the matching build-info and sibling `.tsbuildinfo`/ordinary authored files; only exact configured candidate may be deleted. Include a `dist/` or other authored output file and verify survival.
- Regression acceptance: reproduce the current stale-default scenario with real `tsc` or checked-in exact fixture; after adding `outDir`, the old adjacent file must not be a candidate. Also cover `outFile` and `rootDir`+`outDir` redirect cases if default support remains.
- Exact candidate/path claim is not sufficient by itself: preserve current no-follow checks, Git tracking/ignore protections, filesystem boundaries, and clean-time fresh revalidation. Avoid scanning outside current scope to find configs or following paths through symlinks.

### Gaps
- The project has no checked-in TypeScript 5.9.3 npm-generated fixture; decide whether to commit a small deterministic metadata fixture or keep integration tests synthetic plus a documented local CLI reproduction. The user's constraint here was no repository changes, and none were made.
