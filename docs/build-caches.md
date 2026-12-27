# Build outputs at a glance

One row per output. The evidence for `node_modules/`, npm and TypeScript caches, and for
Jekyll, Bootsnap, PHPUnit, Parcel, build_runner and `flutter test`, is in
[web caches](web-caches.md), and for virtualenvs and pip in [Python caches](python-caches.md).

| Tool | `--only` | Candidate | Evidence beyond its name |
|---|---|---|---|
| Make, Ninja, SCons, Meson, CMake | `object` | `.o`, `.obj` | A relocatable ELF, Mach-O or COFF header, and a build description with a C-family source of the same name beside it, or with a literal target such as `obj/foo.o: src/foo.c` for an existing source, or with the dependencies that the compiler wrote beside the object (Automake's `.deps/`, `foo.d`, Git's `.depend/`), if they start with that object and an existing source |
| Ninja / SCons | `ninja`, `scons` | `.ninja_log`, `.ninja_deps`, `.sconsign.dblite` | Project build file and recognized log, dependency or signature database contents |
| Xcode | `xcode` | `Build/`, `Index.noindex/`, `ModuleCache.noindex/` and the like in a project's `DerivedData/`, whatever that is called | The `info.plist` beside them, or for shared caches in a directory beside them, names a project or workspace that lies above. `SourcePackages/`, logs and test results stay, and so does the `DerivedData/` in your home. A `Build/` with products of any configuration but `Debug*`, unless for the simulator, stays, and so does one with an `.xcarchive` or `.ipa` at its top: they may be what was shipped |
| Visual C++ | `visual-studio` | `.obj`, `.pch`, `.ilk`, `.iobj`, `.ipdb` and the compiler's `vc143.pdb` and `vc143.idb` | MSBuild's `*.lastbuildstate` in the same directory or its `<project>.tlog/`, and a `*.vcxproj` above. An `.obj` that is text, such as a 3D model, stays. The program, its `.pdb` and libraries beside it stay |
| Visual Studio | `visual-studio` | `ipch/`, in `.vs/` or beside the solution, and `.vs/<solution>/FileContentIndex/` | Nothing but `.ipch` or `.vsidx` files in it. The rest of `.vs/` stays, such as breakpoints and layouts |
| Ant / Maven / Gradle | `java` | Individual `.class` | Java class header plus corresponding source in the project or a matching standard compiler layout |
| CMake | `cmake` | `build/`, `out/`, or [any directory](#when-projects-move-their-outputs) that its cache records | `CMakeLists.txt`, plus `CMakeCache.txt`, or `cmake_install.cmake` with CMake's own records in `CMakeFiles/`. [Downloaded dependencies](#dependencies-in-a-cmake-build) go with it only unchanged. A build that may hold settings saved by `menuconfig` stays: Zephyr (`zephyr/.config`), NuttX (`.config`), ESP-IDF with a preset (`sdkconfig`), Sound Open Firmware (`generated/.config`) and TF-M (`kconfig/.config`). So does one in which CPack ran (`_CPack_Packages/`) and left a package or an archive at the top or one level down |
| Meson | `meson` | `build/`, or [any directory](#when-projects-move-their-outputs) that its introspection data records | `meson.build`, plus `meson-private/coredata.dat` and, in `build/`, `build.ninja` |
| Meson wraps | `meson` | One `subprojects/<name>/` | The hash Meson leaves in it equals that of a `[wrap-file]` with a download URL beside it, and nothing in it is newer, as for an archive of FetchContent. Clones of `[wrap-git]`, and a directory that a `[wrap-redirect]` points into, stay |
| Bazel | `bazel` | `execroot/<workspace>/bazel-out/` under a project-local output base | Workspace path recorded by Bazel, generated status files and no server PID file; convenience symlinks are skipped |
| Waf / xmake | `waf`, `xmake` | `build/` | `wscript` and the configuration in `c4che/`, or `xmake.lua` with `.objs/` and `.deps/`. Other output directories are not recognized |
| Buck2 | `buck2` | `buck-out/v2/` | `.buckconfig` and Buck2's `CACHEDIR.TAG`. Stop the daemon first |
| Zig | `zig` | `.zig-cache/`, `zig-cache/` | `build.zig`, hash manifests and a cached build runner of the same release line: `h/<hash>.txt` with `o/<hash>/build` (Zig 0.16 and earlier), or bare `h/<hash>` with `o/<hash>/configurer` (Zig 0.17). Mixed global caches and installed `zig-out/` binaries stay, and so does a cache with the inputs that `zig build --fuzz` found (`f/`) |
| Mix / rebar3 | `mix`, `rebar3` | One compiled app (Mix) or one `ebin/` (rebar3) under `_build/` | Generated `.app` and BEAM files plus a Mix compiler manifest or corresponding local Erlang sources; the shared `_build/` stays, and so does a Mix app whose `priv` is a real directory instead of a link, because the application may have stored files there |
| ElixirLS | `elixir-ls` | `.elixir_ls/` | `mix.exs`, plus an application that Mix compiled in its `build/` |
| Hex | `mix` | One `deps/<package>/` | `mix.exs`, and a `.hex` record in the package with the checksum that `mix.lock` has for it. A file changed or built there since Mix fetched it keeps the package. Git and path dependencies stay |
| Symfony | `php` | One `var/cache/<env>/` | `composer.json`, the compiled `*Container.php`, and the `CACHEDIR.TAG` that Symfony 8.2 and later write; older ones stay. Files in its `sessions/` or `pools/app/` keep it. The rest of `var/` stays |
| tox | `python` | One `.tox/<env>/` | `tox.ini`, `tox.toml` or `[tool.tox]` in `pyproject.toml`; virtualenv metadata and a matching identity of a tox runner or packager (virtualenv or tox-uv); sibling environments stay |
| nox | `python` | One `.nox/<session>/` | `noxfile.py` and `pyvenv.cfg`. An entry that no installer creates keeps it, and so does a `tmp/` in which the session left something |
| Snakemake | `snakemake` | One Conda environment, `.snakemake/conda/<hash>_/` | `Snakefile` or `workflow/Snakefile`, and a hash that is the MD5 of where the environment is and of the `<hash>_.yaml` beside it. It differs, and the environment stays, once the tree has moved, or if a container, pinned versions or a post-deploy script had a part in it. One with variables from `conda env config vars set` stays too. Versions that the workflow leaves open may come back newer. Results, metadata and logs stay |
| Sphinx | `sphinx` | `html/`, `dirhtml/` and `doctrees/` in `_build/` or `build/` | `conf.py` beside that directory, or in `source/` beside it, and Sphinx's own `.buildinfo` or pickled environment. The other formats stay. So do these if executed notebooks are kept beside them (`.jupyter_cache/`, `jupyter_execute/` or `doctrees/nbsphinx/`): those can have taken hours |
| mdBook | `mdbook` | `book/` | `book.toml`, plus the `.nojekyll` with mdBook's own text. mdBook empties the directory before each build |
| Hugo | `hugo` | `public/` | `hugo.*`, `config.*` or `config/_default/`, plus an `index.html` that names Hugo as its generator, as Hugo sees to unless told not to. Hugo does not empty it, so a file at its top that is no page, style, icon or `robots.txt` and is not in `static/`, such as a `CNAME`, keeps it |
| MkDocs | `mkdocs` | `site/` | `mkdocs.yml` or `mkdocs.yaml`, plus the index of its search plugin, `404.html` and `sitemap.xml`. `mkdocs build` empties it first. Another `site_dir` is not recognized |
| Cython | `cython` | `.c`, `.cpp` | Cython's first line, and the `.pyx` or `.py` that it was made from beside it. Only in a Git repository that ignores the file. One in a released source archive stays, also below such a repository: it is there for those who have no Cython |
| setuptools | `setuptools` | `build/` | `setup.py`, `pyproject.toml` or `setup.cfg`, and nothing in it but `lib/` and what setuptools names after the platform, such as `lib.linux-x86_64-cpython-313/`, `temp.*/` and `bdist.*/`, at least one. An editable install in strict mode keeps it |
| coverage.py | `coverage` | `htmlcov/` | The `.gitignore` that coverage.py signs, its `status.json`, and the `.coverage` data beside it, not newer than the report: `coverage html` makes the report of those data again. If the tests ran since, or the data are gone or elsewhere, it stays, as with a file of another kind in it |
| PyInstaller | `pyinstaller` | One `build/<name>/` | `<name>.spec` beside `build/`, plus PyInstaller's `warn-<name>.txt`, `xref-<name>.html` and `Analysis-00.toc`. The program, in `dist/`, stays |
| dbt | `dbt` | `target/` | `dbt_project.yml`, and a `manifest.json` that begins with dbt's schema. Anything that dbt does not write there, such as a DuckDB database, keeps it. The results of the last run (`run_results.json`) go too. `dbt_packages/` stays |
| pre-commit (multiple languages) | `pre-commit` | One completed hook environment | A store inside the project, install-state metadata, and the store database linking the repository to the project's config. Hook repositories stay |
| Terraform / OpenTofu | `terraform` | One installed provider version and platform | Project configuration and a matching `h1:` package hash in `.terraform.lock.hcl`, for packages up to 2 GiB. Other providers, backend metadata and state stay |
| Julia | `julia` | `.julia/compiled/vX.Y/<package>/` inside a project | Package UUID, Julia cache filename and binary precompile header agree. Mixed directories, native package images and the user's default depot stay |
| Dune | `dune` | `_build/` | `dune-project`, plus a `.db` with Dune's header. Manifests in `default/` and `install/`, where Dune deletes what it did not write, don't protect it, nor do the fake `.git` and `.hg` in `.sandbox/`. Any other project or repository inside does, such as a context named in `dune-workspace` or a package that Dune itself builds |
| Cabal | `cabal` | `dist-newstyle/` | `cabal.project` or a `*.cabal` beside it, plus Cabal's build plan and compiler cache |
| Stack | `stack` | `.stack-work/` | `stack.yaml`, plus Stack's `stack.sqlite3` and `install/`. In a package of a larger project: its `*.cabal` or `package.yaml`, plus `dist/<platform>/<compiler>/stack-project-root` (not on Windows, where Stack shortens that path) |
| PureScript | `purescript` | `output/` | `spago.yaml` or `spago.dhall`, plus the compiler's `cache-db.json` and its one-line `package.json`. Anything at the top that is not a compiled module, such as an `index.html`, keeps it |
| shadow-cljs | `shadow-cljs` | `.shadow-cljs/` | `shadow-cljs.edn`, plus `builds/` and the `jar-manifest/*.manifest` files. Compiled JavaScript such as `public/js/` stays |
| fpm (Fortran) | `fpm` | One `build/<compiler>_<hash>/` | `fpm.toml` beside `build/`, plus an `*.o.digest` that fpm writes for each object. `build/dependencies/` stays, so a rebuild needs no network |
| Leiningen | `leiningen` | `target/` | `project.clj`, plus Leiningen's own record in `stale/`. Built jars go too, as with Cargo |
| ReScript | `rescript` | `lib/bs/`, `lib/ocaml/` | `rescript.json` or `bsconfig.json`, plus `compiler-info.json` (ReScript 12) or `.bsbuild` and `.sourcedirs.json` (11) in `lib/bs/`, and compiled `*.cmj` modules in `lib/ocaml/`. The rest of `lib/` stays, and so does the generated JavaScript |
| Mill | `mill` | `out/` | `build.mill` or `build.sc`, plus Mill's `mill-profile.json` and `mill-chrome-profile.json`. Whatever the project's own tasks wrote there goes too |
| Gleam | `gleam` | `build/` | `gleam.toml`, plus `packages/packages.toml`. Edits made to downloaded packages are lost, as with `node_modules/`, and so is what `gleam export` wrote |
| Elm | `elm` | `elm-stuff/` | `elm.json`, plus the `d.dat` that the compiler writes last in a version directory. The saved state of a Lamdera application (`lamdera/.lamdera-bem-dev`) keeps it |
| Lean (Lake) | `lean` | `.lake/build/` | `lakefile.lean` or `lakefile.toml` above `.lake/`, plus the compiled `lib/` and `ir/`. Dependency checkouts in `.lake/packages/` stay; each one's own `.lake/build/` can match. A custom `buildDir` is not recognized. When `lake-manifest.json` names Mathlib, the hint starts with `lake exe cache get`, which downloads what would take hours to build |
| Maven | `maven` | `target/`, or a [configured directory](#when-projects-move-their-outputs) | `pom.xml`, plus `maven-status/`, or the `maven-archiver/pom.properties` of a jar with the project's `artifactId` |
| sbt | `sbt` | `target/` | `build.sbt` and `streams/`. A subproject has no build file of its own: its `target/` also needs the `zinc/*.zip` of a Scala version, and `build.sbt` with `project/build.properties` above |
| Gradle | `gradle` | `build/` | `build.gradle` or `build.gradle.kts`, or below a settings file one of another name, such as `api/api.gradle.kts`, plus the [state of a compiler](#gradle). A release for Android, or the `.dSYM` of one for Apple systems, keeps the directory |
| Bloop | `bloop` | One `.bloop/<project>/` | The `<project>.json` beside it and Bloop's `<project>-analysis.bin` in it. The configuration and `bloop.settings.json` stay |
| sbt meta-build | `sbt` | `project/target/` | `project/build.properties`, `build.sbt` in the project above, and the meta-build's `config-classes/` and `streams/` |
| Gradle state | `gradle` | `.gradle/buildOutputCleanup/`, `.gradle/<version>/` | Settings file plus `cache.properties`, or `fileHashes/fileHashes.lock`; the rest of `.gradle` stays |
| Dart | `dart` | `.dart_tool/` | `pubspec.yaml`, plus `package_config.json`, or the `pub/workspace_ref.json` of a workspace member. Databases of sqflite and the browser profile of `flutter run` keep it |
| Flutter | `dart` | `build/` | `pubspec.yaml`, and the `.last_build_id` that Flutter writes where it assembles an app. A release for Android, Apple or desktop systems, a store archive (`.ipa`, `.xcarchive`) or debug symbols (`.dSYM`, `.symbols`) keeps the directory, as with Gradle; a web build goes |
| Godot 4 | `godot` | `.godot/imported/` | `project.godot`, and only files that Godot named after an asset and its hash, each with the `.md5` record of its source. The import of an asset you deleted goes too. The rest of `.godot/` stays: it may hold export passwords |
| Unity 2019.3+ | `unity` | `Library/` | `Assets/`, `Packages/manifest.json` and `ProjectSettings/ProjectVersion.txt` beside it, and LMDB headers in both `ArtifactDB` and `SourceAssetDB`. A project open in the editor (`Temp/UnityLockfile`) stays, and so does an Android release under `Library/Bee/`. What Unity does not derive from the project is lost: the window layout of older versions, the last open scene, the selected platform and its build options, edits made inside `PackageCache/`, and the import of an asset you deleted |
| Unreal Engine | `unreal` | `Intermediate/` of a project | `*.uproject` beside it, plus the editor's `ReimportCache/` or `Config/CoalescedSourceConfigs/`, or the build tool's `Build/BuildRules/`. An Android release in it keeps it. That of a plugin stays, because one without all of its source needs it, and so do `Binaries/`, `Saved/` and `DerivedDataCache/` |
| Vivado | `vivado` | `<project>.cache/` | `*.xpr` beside it, plus Vivado's `wt/project.wpc`. It holds synthesized IP. Runs, sources and generated output products stay |
| ESP-IDF component manager | `esp-idf` | One `managed_components/<name>/` | Its `.component_hash` is in `dependencies.lock`, and every file matches the SHA-256 in its `CHECKSUMS.json`. A component that is edited, or without checksums, stays |
| .NET | `dotnet` | `bin/`, `obj/` | A project file beside them. `obj/`: NuGet's `project.assets.json`, or for the .NET Framework the list below, named after the project file. A website packaged for Web Deploy (`Package/*.zip`) keeps it. `bin/`: every file in it is on the list that MSBuild keeps in `obj/` for `dotnet clean`, wherever the tree was then. See [.NET](#net). In an artifacts layout, `artifacts/bin/<project>/` and `artifacts/obj/<project>/`, with the project where `project.assets.json` says |
| NuGet with `packages.config` | `dotnet` | One `packages/<id>.<version>/` | A `*.sln` beside `packages/` with a project whose `packages.config` names it, its `.nupkg`, and the signature of nuget.org, which keeps every version. Packages of other feeds, and those that NuGet unpacked without `.signature.p7s` (before about 2018), stay |
| Go | `go` | Programs of 1 MiB or more, named without an extension or `*.test` | A Go build record that names the module of the `go.mod` above, without the checksum of a downloaded one, and a package that still has source files there. The program must be in a Git repository that ignores it, and not in `dist/`, `release/` or `download/` (also in the plural). Tools of other modules stay, and so do programs for Windows. A version that the project's build stamps in needs its own build command |
| SwiftPM | `swift` | `.build/` | `Package.swift` plus the native build system's `build.db`, or its `workspace-state.json` and `debug.yaml`; or, for Swift 6's default Swift Build system, `workspace-state.json`, `manifest.pif` and `out/Intermediates.noindex/XCBuildData/build.db` |
| AWS CDK | `cdk` | `cdk.out/` | `cdk.json`, plus the assembly's `manifest.json` and inner `cdk.out` version file. Another `output` directory is not recognized |
| AWS SAM | `sam` | `build/`, `cache/` and `deps/` in `.aws-sam/` | `template.yaml`, `.yml` or `.json` beside it, plus the `build.toml` that the SAM CLI signs. Pipeline settings stay |
| Nx 18 and later | `node` | `.nx/` | `nx.json`, and nothing in it but `cache/`, with `terminalOutputs/`, and `workspace-data/`. Both go together: with only its index left, Nx reports success and restores no outputs. A `.nx/` with anything else, such as the wrapper `nxw.js`, stays |
| electron-builder | `node` | `<dir>/*-unpacked/` | A `package.json` above that depends on `electron-builder`, its log or effective configuration beside, and Electron's own files. Installers stay, and so does the `.app` for macOS. Without an installer for the same system beside it that is newer, as after `electron-builder --dir`, it stays too |
| SST 3 and later | `node` | `.sst/platform/` | `sst.config.ts`, plus SST's `version`, `config.d.ts`, `src/components/` and `functions/`. The rest of `.sst/` stays, such as the name of your stage |
| Rush | `node` | `common/temp/` | `rush.json`, plus the `last-install.flag` naming this very directory. `rush purge` empties it too. In a tree that has moved, only its `node_modules/` matches |
| npm and Yarn workspaces | `node` | `node_modules/` of a member | The state file in the root's `node_modules/`: npm's `.package-lock.json` and Yarn's `.yarn-state.yml` must name every package in it, Yarn Classic's `.yarn-integrity` only the directory. Of hidden entries, only those of npm, Yarn and common tools such as `.bin/`, `.cache/` and `.vite/` may be there. These go first, while that file is still there; once it is gone, they stay |
| pnpm 8 and later, workspaces | `node` | `node_modules/` of a member | `pnpm-lock.yaml` and the `node_modules/.modules.yaml` of the root. Every package in it must be a link that `importers` in the lockfile names, or with `nodeLinker: hoisted` one that `.modules.yaml` lists there. Any other file or directory keeps it, except hidden ones as above |
| pnpm 8 and later | `node` | `.pnpm-store/` | `pnpm-lock.yaml`, plus the files and package index of store `v3`, `v10` or `v11`. pnpm links the files of `node_modules/` to it, so both have to go to free their space: `node_modules/` alone frees almost none, and the total counts it twice |
| Yarn 2 and later | `node` | `.yarn/cache/`, `.yarn/unplugged/` | `yarn.lock`, which must name every entry: the hash of the package in each name, and for an archive also the start of its checksum. An archive added or replaced by hand keeps the cache, and a package that `package.json` asks to unplug, as `yarn unplug` does for editing, keeps `.yarn/unplugged/`. Edits made inside an archive are lost, as with `node_modules/`. The rest of `.yarn/` stays, such as patches and releases |
| Nitro (Nuxt, SolidStart, TanStack Start) | `node` | `.output/` | The `nitro.json` that Nitro writes, and the configuration of Nitro, Nuxt, SolidStart or Vite beside it, which a deployed copy lacks |
| Next.js static export | `node` | `out/` | `.next/export-detail.json` names this very directory, which holds the `_next/static/<build ID>/` of the build in `.next/`, and `.next/` itself qualifies |
| VitePress | `node` | `.vitepress/dist/` | A VitePress configuration beside it, plus its `hashmap.json`, `404.html` and `assets/` |
| Astro | `node` | `dist/` | `astro.config.*`, plus its `_astro/`, or with an adapter `client/_astro/` and `server/entry.mjs`. `astro build` empties it first. Another `outDir` or `build.assets` is not recognized |
| Docusaurus | `node` | `build/` | `docusaurus.config.*`, and a `404.html` that names Docusaurus as its generator |
| Docusaurus | `node` | `.docusaurus/` | A Docusaurus configuration, plus the copy of it that Docusaurus marks as generated, and `site-metadata.json` |
| Storybook | `node` | `storybook-static/` | `.storybook/main.*`, plus its `index.json`, `iframe.html` and `sb-manager/` |
| Gatsby | `node` | `.cache/` | `gatsby-config.*`, plus Gatsby's saved state and LMDB cache. `public/` stays, because Gatsby keeps files that were put there |
| React Router | `node` | `build/` | `react-router.config.*`, plus the route manifest in `client/assets/` |
| moon | `node` | `.moon/cache/` | `.moon/workspace.yml` or `.pkl`, plus the `CACHEDIR.TAG` that moon signs |
| wireit | `node` | `.wireit/` | `package.json`, plus the `fingerprint` of a script |
| Serverless Framework 3 | `node` | `.serverless/` | `serverless.*`, plus the packaged service's state and CloudFormation template |
| Hardhat 2 and 3 | `hardhat` | `artifacts/`, `cache/` | `hardhat.config.*`, and every file says that Hardhat wrote it (`"_format": "hh…`). Anything else, such as a list of deployed addresses or the history of its console, keeps that directory. `ignition/` and `deployments/` stay, as do directories of other names |
| Foundry | `foundry` | `out/`, `cache/`, or what `foundry.toml` calls them in the default profile | `foundry.toml`. In `out/`, every file must start like those of `forge`; `cache/` may hold only the compiler's and the linter's index. Inputs that made a fuzz or invariant test fail keep it, and so do records of a deployment, whose other part in `broadcast/` stays, too |
| CocoaPods | `cocoapods` | `Pods/` | `Podfile`, and a `Pods/Manifest.lock` byte-for-byte equal to `Podfile.lock`. Edits made inside installed pods are lost, as with `node_modules/` |
| Pixi | `pixi` | One `.pixi/envs/<name>/` | `pixi.lock`, and a `conda-meta/pixi` recording this name and the manifest beside `.pixi`. Global tools in `~/.pixi/envs`, moved projects, `.pixi/config.toml` and environments with variables from `conda env config vars set` stay. Packages added by hand with `pip` are lost, as with a virtualenv |
| PlatformIO | `platformio` | `.pio/build/` | `platformio.ini` beside `.pio`, plus the `project.checksum` that makes PlatformIO itself wipe the directory. `.pio/libdeps/` and a custom `build_dir` stay |
| vcpkg (manifest mode) | `vcpkg` | `vcpkg_installed/` | `vcpkg.json`, plus `vcpkg/manifest-info.json` (in vcpkg-tool 2025-01-29 but not 2024-07-10) and the `vcpkg/status` database. A classic `installed/` stays |
| vcpkg (a clone in the project) | `vcpkg` | `buildtrees/`, `packages/` | `.vcpkg-root` beside them, plus vcpkg's `*.vcpkg_abi_info.txt` or `BUILD_INFO`. `installed/` stays, and so does `downloads/`. A source unpacked with `--editable` keeps `buildtrees/` |
| Verilator | `verilator` | `obj_dir/` | The `*__verFiles.dat` that Verilator writes names a source that is still there. Waveforms or coverage data anywhere in it, or a `logs/`, keep it |
| clangd | `clangd` | `.cache/clangd/index/` | Only index files with clangd's header. The one in your home stays |
| libtool | `libtool` | `.libs/` | A Makefile there or above, and for each entry the file beside `.libs/` that libtool signed: `foo.lo` for an object, whose source must exist, `libfoo.la` for a library, and the script that starts a program. `make` alone looks at those files and does not notice, so run `make clean` first |
| Autoconf | `autoconf` | `autom4te.cache/` | `configure.ac` or `configure.in`, plus autom4te's `requests` |
| R | `r` | `<package>.Rcheck/` | `DESCRIPTION`, plus `00check.log` |
| VS Code tests | `vscode` | One `.vscode-test/vscode-<platform>-<x.y.z>/` | A `package.json` that depends on `@vscode/test-electron`, `@vscode/test-cli` or `vscode-test`, and the `is-complete` written after the download. Settings and extensions beside it stay, and so do Insiders builds and one holding a portable `data/` |
| rustup | `rustup` | One `toolchains/<x.y.z>-<target>/` | See [toolchains](#toolchains-inside-a-project): the channel manifest in it is of that release |
| elan (Lean) | `lean` | One `toolchains/leanprover--lean4---v<version>/` | See [toolchains](#toolchains-inside-a-project): its `version.h` says the same release or release candidate |
| Gradle Wrapper | `gradle` | One `wrapper/dists/gradle-<version>-<bin or all>/<hash>/` | See [toolchains](#toolchains-inside-a-project): the hash is of that release's address on `services.gradle.org`, and the `.zip.ok` is there. A `gradle.properties` or an init script added to the distribution keeps it |

### Tool names

`--only` takes these names; each covers every output buildshed recognizes for that ecosystem:

| `--only` | Covers |
|---|---|
| `cargo` | `target/`, any other target directory that Cargo created, such as `target-wasm/`, or the intermediate cache of a split build. Without an ordinary build, also one within `target/`, such as `llvm-cov-target/` or that of `cargo fuzz coverage`, which only the same tool brings back. If it holds what no build brings back, only `debug/` and the `deps/`, `build/` and `incremental/` of the other profiles go. That is so for packages (`bundle/` of Tauri and cargo-bundle in any profile but `debug/`, `debian/`, `generate-rpm/`, `wix/`, `distrib/` of cargo-dist, `wheels/`, and a `.dmg`, `.msi`, `.deb` or `.AppImage` in `release/`), the `deploy/*-keypair.json` of a Solana program, the history of Criterion's benchmarks (`criterion/`), and what `cargo test-fuzz` keeps (`corpus/`, `afl/output/`) |
| `dart` | `.dart_tool/`, also of workspace members, Flutter `build/`, build_runner and Flutter test caches |
| `go` | Programs built from the module they are in, a build cache (`GOCACHE`) below its `go.mod` unless it holds inputs that fuzzing found or files of other tools, and `vendor/`, but not those of Go itself. A module cache (`pkg/mod/`) stays, contents included |
| `java`, `ninja`, `object`, `scons`, `typescript` | Individual generated files (`.class`, Ninja logs, objects, `.sconsign.dblite`, `.tsbuildinfo`) |
| `node` | `node_modules/` (npm, pnpm, Bun, Deno, and Yarn including `nodeLinker: pnpm` since 4.17), project npm and Yarn caches and pnpm stores, Turborepo, Angular, Parcel, Next.js, Vite and bundler caches, and the outputs of web frameworks and monorepo tools above |
| `php` | Composer `vendor/`, the PHPUnit cache and Symfony's |
| `python` | Virtualenvs, Conda environments, `__pycache__/`, pytest, mypy and Ruff caches, pip wheel caches, tox and nox environments |
| `ruby` | Installed bundles, Jekyll and Bootsnap caches |
| `worktree` | Inactive linked Git worktrees |
| Any other name in the table above | The outputs there |

### Dependencies in a CMake build

What FetchContent (or CPM) downloaded into `_deps/` goes with the build only if CMake's own
record names a remote source and nothing has changed since:

- a Git clone has no local changes, commits, stashes, submodules, linked worktrees, hooks or
  exclude rules;
- in an unpacked archive, nothing is newer than its download stamp. On Unix, a file replaced
  by an older one (`cp -p`, `rsync -a`) counts as newer too, unless the whole tree was copied,
  or had its owner or permissions changed, since the download; on Windows it goes unnoticed.

Any other `_deps/<name>-src/` keeps the build, as does one in a tree that has moved: the record
says where it was. So does any other project inside a build.

### Gradle

Any one of these shows that Gradle compiled into `build/`:

| Compiler | In `build/` |
|---|---|
| Android | `intermediates/` |
| Any that generates sources | `generated/sources/` |
| Java | `classes/java/main/` and `tmp/compileJava/previous-compilation-data.bin` |
| Kotlin before 2.4 | `classes/kotlin/main/` and `tmp/compileKotlin/previous-compilation-data.bin` |
| Kotlin 2.4 and later | `classes/kotlin/`, and in `kotlin/compileKotlin/` (`compileKotlinJvm/` or the like in multiplatform projects) `cacheable/last-build.bin` with a `shrunk-classpath-snapshot.bin` in `classpath-snapshot/` (2.4) or `cacheable/` (2.5) |

An APK, app bundle, `mapping.txt` or `native-debug-symbols.zip` of any variant but debug under
`outputs/` keeps the directory: a new build does not reproduce what was shipped, and its crash
reports need those files. So does the `.dSYM` of a Kotlin/Native release under `bin/`, and an
installer of Compose (`compose/binaries/`) or jpackage (`jpackage/`).

### Data in a JVM build

Some tools keep data in `target/` or `build/` between runs, and a new build does not bring it
back. A Maven, sbt or Gradle output with any of these stays:

| Tool | In the output |
|---|---|
| JHipster | An H2 database in `h2db/db/` |
| Ktor's tutorial | One at the top, where [any database](../README.md#how-it-decides) keeps an output |
| App Engine's development server | `<application>/WEB-INF/appengine-generated/local_db.bin` |
| Corda's `deployNodes` | `nodes/<name>/persistence.mv.db` |
| Lagom | `embedded-cassandra/` |
| JQF | `fuzz-results/`, with the inputs that made a test fail |

### .NET

The list lies in `obj/`, so `clean` deletes `bin/` first. Once `obj/` alone is gone, for
example with `--candidate`, `bin/` stays until the next build writes a new list.

`bin/` stays if anything in it could be more than build output:

- a file that is not listed, such as a log, an upload or a new database. Only what the
  packages of xUnit, ASP.NET's tests, SqlClient and code coverage write on their own may be
  missing from the list;
- `publish/` and packages (`.nupkg`, `.vsix`, `.msi`, `.msix`, `.appx`, `.apk`, `.aab`, `.ipa`),
  which may be what was shipped;
- a file that differs from the project's own at the same relative path, such as an edited
  `appsettings.json` or a database that the program has written to since;
- any other file changed after the last build. A change before it goes unnoticed if the
  file came from another project.

### Toolchains inside a project

With `RUSTUP_HOME`, `ELAN_HOME` or `GRADLE_USER_HOME` set, a project keeps its own
compilers. Each exact release is a candidate of its own, whatever that directory is
called. The directory must be in the scanned project, at most two levels deep, and
the project must be of that tool: `Cargo.toml` or `rust-toolchain`, `lean-toolchain` or a
lakefile, `gradle/wrapper/gradle-wrapper.properties`. Any other, such as those in
`~/.rustup`, `~/.elan` and `~/.gradle`, is protected as installed for all projects. So
is one in the home of another user, which a shell's settings, `.ssh/` or the like give away.

- `stable`, `nightly` (dated ones too) and custom or linked toolchains stay: the same name
  may bring something else back, or nothing.
- The rest of the directory stays: settings, credentials, `CARGO_HOME`, caches.
- Components and targets added to a Rust toolchain come back only if `rust-toolchain.toml`
  lists them. Edits made inside a toolchain are lost, as with `node_modules/`.
- These need the network, and the publisher to keep the release. All four still offered
  versions from years ago in December 2026. To archive a tree for longer than you trust
  that, protect the directory with a `.buildshedkeep`.
- Not recognized, because nothing tells an official download from the user's own files:
  `setup-envtest` binaries (`sideload` stores any build as if it were downloaded),
  `.dotnet/` (often a daily build that is gone later), and Go tools in `bin/`.

### When projects move their outputs

| Tool | Reads | Limits |
|---|---|---|
| Cargo | `[build].target-dir` and `build-dir` in project `.cargo/config` (preferred) or `.cargo/config.toml` | Literal project-relative paths. Any directory but the default one needs the `CACHEDIR.TAG` that Cargo writes when it creates it, and a `Cargo.toml` above |
| Composer | `config.vendor-dir` in `composer.json`, plus `composer.lock` | It may hold only installed packages, their commands in `bin/`, and what Composer, PHPUnit and well-known plugins generate; anything else, such as `lib/helpers.php`, keeps it |
| npm | Literal project `.npmrc` cache setting and lockfile integrity | The user's shared cache stays |
| pre-commit | The store database, wherever the store lies in the project | It must register this project's config and no other. The user's default store stays |
| Maven | Literal project-relative `<build><directory>` in the nearest `pom.xml` | Requires generated `maven-status/` or `maven-archiver/`; does not evaluate plugins, profiles or `${…}` |
| CMake | Generated `CMakeCache.txt` records the source and build directories | A custom `-B` directory, or an Android module's `.cxx/`, must contain `CMakeFiles/cmake.check_cache`, and the recorded path from the build to its source must lead to a `CMakeLists.txt` inside the scan root, above the build or beside it. So a tree that was moved or copied still matches, but not a build that was renamed or moved within it |
| Meson | Generated `meson-info/meson-info.json` records `directories.source` and `directories.build` | Any directory name; the recorded path must lead to a `meson.build` as for CMake |

Environment variables such as `CARGO_TARGET_DIR` are ignored, so the same tree
gives the same answer in every shell.

A setting selects **where to look**, not what to delete. Buildshed still requires generated contents within the scoped project. It never runs project build scripts. Bazel output symlinks are boundaries; a shared external output base stays untouched.

For Cargo with a separate `build-dir`, Buildshed selects only the intermediate cache.
It requires `.rustc_info.json` and a single `debug/` or `release/` profile with
`.cargo-build-lock`, `build/` and `incremental/`. The separate directory of
finished binaries stays. Use literal project-relative config paths; Buildshed skips
templates and configs with `include`.

**Checked with real builds:** Make, SCons, CMake (Unix Makefiles) and Meson (Ninja) produced five eligible outputs in a disposable macOS fixture. Cleaning removed all five and kept every source file. Separate runs verified Make's `obj/unit.o`, a custom CMake `-B owned/debug` directory and Cargo's configured `cache/rust/` target. A real tox environment qualified. With Swift 6.4.2, `swift build` and `swift build -c release` produced `.build/` directories that qualified; after cleaning, both rebuilt and ran. In Linux containers: inih's `meson setup builddir` and `meson setup build` (Meson 1.0.1) both qualified, and a copy whose `meson-info.json` named another source or build directory did not; after cleaning, both reconfigured, built and passed `meson test`. Gradle 9.9.3 with Kotlin 2.4.21 (`gradle init --type kotlin-application`) produced a qualifying `app/build/`. Zig 0.17.0's `zig init && zig build` produced a qualifying `.zig-cache/`. sbt 1.13.1 with Scala 3.10.1 produced qualifying `target/` and `project/target/`. Each rebuilt and ran after cleaning. AWS CDK CLI 2.1151.0 and vcpkg-tool 2026-11-30 (zlib) produced qualifying `cdk.out/` and `vcpkg_installed/`; `cdk synth` and `vcpkg install`, here from its binary cache, restored identical files. PlatformIO Core 6.2.0 (`platform = native`) produced a qualifying `.pio/build/`; `pio run` rebuilt it and the program ran. CocoaPods 1.17.0 wrote identical lockfiles, and `pod install --deployment` restored `Pods/`. Pixi 0.87.0 environments, default and named, qualified and came back with `pixi install --frozen --environment <name>`. A virtualenv holding anything a creator or installer doesn't put at its top level, such as `notes.txt`, is kept as protected, contents included.
