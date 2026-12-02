# Build outputs at a glance

| Tool | Candidate | Evidence beyond its name |
|---|---|---|
| Make, Ninja, SCons, Meson, CMake | `.o`, `.obj` | Build description, same-directory C-family source and a relocatable ELF, Mach-O or COFF header |
| Ninja / SCons | `.ninja_log`, `.ninja_deps`, `.sconsign.dblite` | Project build file and recognized log, dependency or signature database contents |
| Ant / Maven / Gradle | Individual `.class` | Java class header plus corresponding source in the project or a matching standard compiler layout |
| CMake / Meson | Build directory | Project descriptor and generated CMake metadata, or Meson `coredata.dat` and `build.ninja` |
| Dune / Cabal | `_build/`, `dist-newstyle/` | Dune's `.db` and `.digest-db`, or Cabal's build plan and compiler cache |
| Maven / sbt / Gradle | `target/`, `build/` | Project manifest and tool-specific compiler or build metadata |
| Gradle | `.gradle/buildOutputCleanup/` | Settings file plus `cache.properties`; the rest of `.gradle` stays |

### When projects move their outputs

| Tool | Reads | Override |
|---|---|---|
| Cargo | `[build].target-dir` in project `.cargo/config.toml` | `CARGO_TARGET_DIR`; relative values resolve from the working directory |
| Composer | `config.vendor-dir` in `composer.json`, plus `composer.lock` | `COMPOSER_VENDOR_DIR` |
| npm | Literal project `.npmrc` cache setting and lockfile integrity | `npm_config_cache` / `NPM_CONFIG_CACHE` |

A setting selects **where to look**, not what to delete. Purgo still requires generated contents within the scoped project. It never runs project build scripts. Bazel output symlinks are boundaries; a shared external output base stays untouched.

**Checked with real builds:** Make, SCons, CMake (Unix Makefiles) and Meson (Ninja) produced five eligible outputs in a disposable macOS fixture. Cleaning removed all five and kept every source file. A separate Cargo build produced the configured `cache/rust/` target.
