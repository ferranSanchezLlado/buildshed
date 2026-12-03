# Build outputs at a glance

| Tool | Candidate | Evidence beyond its name |
|---|---|---|
| Make, Ninja, SCons, Meson, CMake | `.o`, `.obj` | Build description, same-directory C-family source and a relocatable ELF, Mach-O or COFF header |
| Ninja / SCons | `.ninja_log`, `.ninja_deps`, `.sconsign.dblite` | Project build file and recognized log, dependency or signature database contents |
| Make (separate object directory) | `.o`, `.obj` | A literal target such as `obj/foo.o: src/foo.c`, existing same-stem source, and a relocatable object header |
| Xcode / Visual C++ MSBuild | `XCBuildData/`, `<project>.tlog/` | Project-local DerivedData build database and manifest, or matching `.vcxproj` and both compiler tracking logs |
| Ant / Maven / Gradle | Individual `.class` | Java class header plus corresponding source in the project or a matching standard compiler layout |
| CMake / Meson | Build directory | Project descriptor and generated CMake metadata, or Meson `coredata.dat` and `build.ninja` |
| Bazel | `execroot/<workspace>/bazel-out/` under a project-local output base | Workspace path recorded by Bazel, generated status files and no server PID file; convenience symlinks are skipped |
| Zig | `.zig-cache/`, `zig-cache/` | `build.zig`, hash manifests and a cached build runner; mixed global caches and installed `zig-out/` binaries stay |
| Mix / rebar3 | One compiled app (Mix) or one `ebin/` (rebar3) under `_build/` | Generated `.app` and BEAM files plus a Mix compiler manifest or corresponding local Erlang sources; the shared `_build/` stays |
| tox | One `.tox/<env>/` | `tox.ini`, virtualenv metadata and a matching tox runner identity; sibling environments stay |
| pre-commit (multiple languages) | One completed hook environment | Explicit local cache setting, install-state metadata, and the store database linking the repository to the project's config. Hook repositories stay |
| Terraform / OpenTofu | One installed provider version and platform | Project configuration and a matching `h1:` package hash in `.terraform.lock.hcl`. Other providers, backend metadata and state stay |
| Julia | `.julia/compiled/vX.Y/<package>/` inside a project | Package UUID, Julia cache filename and binary precompile header agree. Mixed directories, native package images and the user's default depot stay |
| Dune / Cabal | `_build/`, `dist-newstyle/` | Dune's `.db` and `.digest-db`, or Cabal's build plan and compiler cache |
| Maven / sbt / Gradle | `target/`, `build/` | Project manifest and tool-specific compiler or build metadata |
| Gradle | `.gradle/buildOutputCleanup/` | Settings file plus `cache.properties`; the rest of `.gradle` stays |

### When projects move their outputs

| Tool | Reads | Override |
|---|---|---|
| Cargo | `[build].target-dir` in project `.cargo/config.toml` | `CARGO_TARGET_DIR`; relative values resolve from the working directory |
| Composer | `config.vendor-dir` in `composer.json`, plus `composer.lock` | `COMPOSER_VENDOR_DIR` |
| npm | Literal project `.npmrc` cache setting and lockfile integrity | `npm_config_cache` / `NPM_CONFIG_CACHE` |
| Maven | Literal project-relative `<build><directory>` in the nearest `pom.xml` | Requires generated `maven-status/`; does not evaluate plugins, profiles or `${…}` |
| CMake | Generated `CMakeCache.txt` records the source and build directories | A custom `-B` directory must match both recorded paths and contain `CMakeFiles/cmake.check_cache` |

A setting selects **where to look**, not what to delete. Purgo still requires generated contents within the scoped project. It never runs project build scripts. Bazel output symlinks are boundaries; a shared external output base stays untouched.

**Checked with real builds:** Make, SCons, CMake (Unix Makefiles) and Meson (Ninja) produced five eligible outputs in a disposable macOS fixture. Cleaning removed all five and kept every source file. Separate runs verified Make's `obj/unit.o`, a custom CMake `-B owned/debug` directory and Cargo's configured `cache/rust/` target. A real tox environment qualified; an ordinary virtualenv under `.nox` did not.
