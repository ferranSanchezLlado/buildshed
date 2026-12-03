# Manifest-aware cleanup opportunities: native, JVM, .NET, Go

## What does Purgo already recognize, and what does recent history imply?

### Takeaway
Purgo already has relatively evidence-heavy native/JVM/.NET/Go rules rather than name-only deletion: custom CMake outputs require cache metadata tying output and source to scope; Maven's literal project-relative build directory is parsed conservatively; .NET `obj` needs `project.assets.json` and a sibling project; Go's `vendor` needs `go.mod` and a `modules.txt` marker. No clear CMake expansion is indicated; .NET `bin` is only a speculative candidate pending safe ownership evidence.

### Cited Findings
- `src/rules/cmake.rs` has two paths: conventional `build`/`out` names require CMake-generated metadata, while `configured` checks every scanned directory and accepts a custom name when bounded regular cache data has exact `CMAKE_CACHEFILE_DIR` equality and `CMAKE_HOME_DIRECTORY` matches the nearest in-scope `CMakeLists.txt`. Cache paths are compared, never followed to establish ownership. [Purgo CMake rule](../../src/rules/cmake.rs)
- `src/rules/jvm.rs` recognizes sbt `target/streams`, Gradle `build/` with generated markers, and Maven outputs only when `maven-status` exists and the nearest in-scope POM has an unambiguous, literal, relative `<build><directory>` matching the output. It does not evaluate variables/plugins/profiles. [Purgo JVM rule](../../src/rules/jvm.rs); [Purgo build-cache coverage](../../docs/build-caches.md)
- .NET `obj/` requires `project.assets.json` and a regular sibling `.csproj`, `.fsproj`, or `.vbproj`; `.trx` and `.binlog` are explicitly review-only. [Purgo .NET rule](../../src/rules/dotnet.rs)
- Go `vendor/` requires sibling `go.mod` and the presence of `vendor/modules.txt`, not a directory name alone. Current code checks the marker's file status/presence; it does not parse the inventory or reject it for being empty. [Purgo Go rule](../../src/rules/go.rs)
- Recent git history (2026-12-04) shows emphasis on rule dispatch, scan boundaries, evidence checks, scoped cleanup, and test/fixture consolidation; older commits expanded project-owned outputs. This suggests additions should preserve exact scope and near-miss tests, not widen generic matching. Local repository history inspected; no public remote URL was established.
- Installed command checks in the current environment found only `/usr/bin/javac` among `cmake`, `go`, `dotnet`, `javac`, `mvn`, `gradle`, and `ninja`. Therefore real-tool validation for CMake/Go/.NET/Maven/Gradle is unavailable here; synthetic fixtures are feasible.

### Inferences
- Treat configuration as a locator, not sufficient deletion authority: require generated tool-specific output markers as well, and keep path resolution within the active scanner scope.
- Small, bounded parsers of stable machine-generated formats fit current code patterns; executing build tools or evaluating arbitrary build scripts is inconsistent with documented safety policy.

### Gaps
- No remote URL was available from the repository inspection, so local recent commit history is summarized without a falsely attributed upstream link.
- The current machine lacks most candidate build tools, preventing independent real-build fixture generation for them.

## Which manifest/inventory-aware feature candidates are worthwhile?

### Takeaway
No clear CMake custom-directory gap remains: current configured-output recognition already runs across scanned directories, independent of basename, and checks cache ownership. CMake preset/File API parsing is therefore low-value absent a demonstrated case the current recognizer misses. The only plausible new candidate in this scope is .NET `bin` output, but its safety and usefulness remain unproven; Go global caches/module cache are not project cleanup targets.

### Cited Findings
- CMake File API replies live under `<build>/.cmake/api/v1/reply/`; an index JSON references codemodel objects, whose directory objects describe build paths relative to the top-level build directory. The API is generated machine-readable metadata, but it does not presently establish a missing basename-independent discovery capability in Purgo. [CMake File API, “Reply Index File” and codemodel v2](https://cmake.org/cmake/help/latest/manual/cmake-file-api.7.html#v1-reply-index-file)
- CMake configure presets can set `binaryDir`, so valid build trees need not be named `build` or `out`. Presets support macros and inheritance; parsing the full schema safely costs more than reading the already-generated CMake cache. [CMake Presets](https://cmake.org/cmake/help/latest/manual/cmake-presets.7.html)
- CMake's cache itself records the binary and source directories, and Purgo's configured recognizer already tests those values on scanned directories of arbitrary names. Preset parsing or File API support would duplicate this capability unless a concrete uncaught layout is shown. [Purgo CMake rule](../../src/rules/cmake.rs)
- Microsoft's `dotnet run` docs say build outputs go to `bin/<configuration>/<target>` and temporary files to `obj`; `dotnet` commands also accept `--artifacts-path`, and publish accepts `-o`/`--output`. Output location is configurable, so fixed `bin` names do not cover all builds. [dotnet run](https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-run); [dotnet build](https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-build); [dotnet publish](https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-publish)
- Go documents `GOCACHE` as a cache location (default user cache) and `GOMODCACHE` as downloaded modules; `go clean -cache` and `go clean -modcache` deliberately clear these tool-managed shared stores. Go's build cache automatically trims old data. [Go command cache docs](https://pkg.go.dev/cmd/go#hdr-Build_and_test_caching); [Go environment docs](https://pkg.go.dev/cmd/go#hdr-Environment_variables)
- Go vendoring is generated module inventory: `go mod vendor` writes `vendor/modules.txt`, and the Go tool checks its consistency with `go.mod` when operating on the vendored modules. Purgo currently checks for the marker's presence only; treating it as parsed/validated inventory or rejecting empty content would be a behavior change that needs evidence and fixtures. [Go Modules Reference, “Vendoring”](https://go.dev/ref/mod#vendoring); [Purgo Go rule](../../src/rules/go.rs)
- Gradle's `build` directory is conventional but can be changed through `layout.buildDirectory`; Gradle itself exposes a `clean` task for build output. A config-driven arbitrary output parser would need to account for arbitrary task outputs, not merely the built-in directory. [Gradle working with files](https://docs.gradle.org/current/userguide/lazy_configuration.html#working_with_files_in_lazy_properties); [Gradle common tasks](https://docs.gradle.org/current/userguide/command_line_interface.html#sec:common_tasks)
- Maven says `target` houses build output; custom project build directories are configured through the project build directory, while plugins may independently configure outputs. Purgo's literal `<build><directory>` handling avoids guessing plugin-defined paths. [Maven standard directory layout](https://maven.apache.org/guides/introduction/introduction-to-the-standard-directory-layout.html); [Purgo build-cache coverage](../../docs/build-caches.md)

### Inferences
- **CMake preset/File API support: low priority.** Purgo's configured recognizer is dispatched for each scanned directory, so it already supports arbitrary-named custom build directories when their cache has matching source/build paths and required generated markers. Presets might explain intended configuration but do not fill a demonstrated discovery gap; first require a reproducible miss before adding parsing complexity.
- **.NET bin cleanup cost: medium-high / uncertain safety**. `bin` can contain multi-framework/runtime/configuration outputs, publish assets and app-specific data. Add only leaf output candidates with sibling project provenance and unmistakable SDK-generated files; preserve an entire output containing nested projects or unexplained files. `obj` already captures the strongest safe restore intermediate.
- **Go caches: reject as project cleanup candidate**. These are shared, user-level stores and Go offers its own cache lifecycle command; a project-level scanner cannot safely identify exclusive ownership. A dedicated explicit cache command would be a different product scope.
- **Go generated binaries or `pkg/`** lack adequate shared, stable inventory evidence in the checked sources; no deletion rule is justified from this research.

### Gaps
- CMake File API specifies the reply format, but this research did not establish that ordinary configured builds generate replies absent a client query; do not make File API a mandatory marker. More importantly, current Purgo logic already handles arbitrary-named configured outputs, so no additional File API/preset case has been demonstrated.
- No authoritative source found documenting a stable generated inventory that reliably maps arbitrary .NET `bin` contents to one project and safely separates publishable/user data.
- No evidence found supporting removal of arbitrary Go module/build cache subtrees as project-owned artifacts. The Go documentation describes `modules.txt` as generated/consistency-checked inventory, but does not establish that Purgo should parse it or reject an empty file; current marker-presence behavior should remain unless a concrete false-positive fixture motivates tightening.

## What scoped acceptance criteria and failure cases should an implementation require?

### Takeaway
Any addition should have exact positive fixtures plus near-miss and preservation tests at the CLI integration level, with bounded regular-file reads and no symlink following. Prefer adding one tightly scoped CMake test path over expanding multiple ecosystems without real-tool evidence.

### Cited Findings
- Purgo's CMake unit test verifies accepted generated metadata, rejects a cache naming a different build path, rejects duplicate cache keys, and demonstrates that generic `Makefile`/`build.ninja` do not qualify. [Purgo CMake tests](../../src/rules/cmake.rs)
- Purgo's Maven integration test verifies a custom literal directory is only removed when scan scope includes the project, preserves stale default `target/` when an override is active, and rejects plugin configuration/comment-only pseudo-settings. [Purgo JVM integration tests](../../tests/ecosystems/jvm_outputs.rs)
- Purgo's native integration fixtures check positive outputs and preserve sibling shared/external data, mixed caches, nested projects, and symlinked evidence; these provide a good template for new native tests. [Purgo native integration tests](../../tests/ecosystems/native_extra.rs)
- CMake preset `binaryDir` may use macros and preset selection affects which configure preset is used; simple text search is not sufficient to resolve it reliably. [CMake Presets](https://cmake.org/cmake/help/latest/manual/cmake-presets.7.html)
- Go cache is shared across builds and usually maintained automatically; `go clean -cache` clears all cache data, underscoring that it is not naturally project-exclusive. [Go command cache docs](https://pkg.go.dev/cmd/go#hdr-Build_and_test_caching)
- .NET output directory/configuration/target dimensions and explicit output options vary; the mere combination `bin/` + project file is weak evidence. [dotnet run](https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-run); [dotnet publish](https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-publish)

### Inferences
- **CMake regression acceptance (already supported)**: retain/add an integration fixture with `CMakeLists.txt` and an oddly named scanned output containing `CMakeCache.txt`, unique exact `CMAKE_HOME_DIRECTORY` and `CMAKE_CACHEFILE_DIR`, and `CMakeFiles/cmake.check_cache`; confirm it is accepted only when both paths match reached paths and source is in scope. This verifies existing behavior, not a feature gap. If File API support is later proposed, require bounded valid JSON cross-checked against the cache and a concrete fixture the current logic misses.
- **CMake near misses/failures**: reject missing/truncated/oversized/non-UTF8 cache, duplicate or conflicting keys, source mismatch, output mismatch, out-of-scope project, symlinked marker/cache, absent generated marker, similarly named unrelated directory, and generic Make/Ninja files alone. On parse ambiguity, leave intact.
- **Preset extension acceptance if pursued**: only support a documented narrow schema (explicit literal `binaryDir`, no macro expansion/inheritance unless fully implemented); then still require generated CMake ownership metadata. Reject variable/macro, inherited, malformed, duplicate-name or condition-dependent cases rather than guessing. Test that unsupported preset syntax preserves output.
- **.NET candidate acceptance if pursued**: first identify a real, reproducible SDK-generated marker beyond folder name, test single- and multi-TFM/runtime builds, publish output, custom artifacts path, and ensure a project file nested inside the output blocks deletion. Until that is established, keep current `obj` rule only.
- **Go acceptance**: retain current `go.mod` + present `vendor/modules.txt` behavior. Fixtures should reject plain vendor sources and missing marker, preserve nested-project boundaries, and reject symlinked evidence. Do not add an “empty `modules.txt` is invalid” condition by assumption: the current implementation treats marker presence as sufficient, and the cited upstream reference does not establish the proposed empty-file rejection. If tightening is proposed, first establish whether empty files can occur in legitimate generated vendor trees and add both positive and adversarial fixtures. Keep GOCACHE/GOMODCACHE explicitly excluded.
- If real toolchains become installed, validate positive candidates by creating minimal disposable projects, building, scanning/cleaning, and verifying source/configuration survives; synthetic fixtures alone cannot verify version-specific generated layout.

### Gaps
- Real CMake, Go, .NET, Maven, Gradle and Ninja execution was not possible in the current environment; installed tool only includes `javac`. Acceptance criteria above are proposed test design, not empirical validation.
- No sample real-world corpus was available to quantify how often .NET `bin` cleanup would yield useful recoverable space or establish safe output ownership.
