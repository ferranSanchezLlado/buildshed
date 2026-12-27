//! Every rule, in the order [`super::recognize`] tries them, and every project
//! marker. Configured outputs can collide with conventional names, so the order
//! matters.

use super::*;

pub(super) const RULES: &[(&str, Rule)] = &[
    (
        "cargo",
        Rule::Terminal(
            &[".rustc_info.json", "debug", "release"],
            cargo::has_output_markers,
            cargo::recognize,
        ),
    ),
    ("cargo", Rule::Check(cargo::intermediates)),
    (
        "php",
        Rule::Terminal(
            &["composer"],
            composer::has_output_markers,
            composer::vendor,
        ),
    ),
    ("php", Rule::Check(composer::phpunit)),
    ("php", Rule::Holding(&["CACHEDIR.TAG"], composer::symfony)),
    ("node", Rule::Check(javascript::node::tool_cache)),
    ("node", Rule::Check(javascript::npm_cache::recognize)),
    ("node", Rule::Check(javascript::yarn::recognize)),
    (
        "cmake",
        Rule::Holding(&["CMakeCache.txt"], native::cmake::configured),
    ),
    (
        "meson",
        Rule::Holding(&["meson-info"], native::meson::configured),
    ),
    (
        "meson",
        Rule::Holding(
            &[".meson-subproject-wrap-hash.txt"],
            native::meson::subproject,
        ),
    ),
    ("julia", Rule::Fallible(julia::recognize)),
    ("terraform", Rule::Check(terraform::recognize)),
    ("pre-commit", Rule::Check(python::pre_commit::recognize)),
    ("zig", Rule::Fallible(native::bazel_zig::zig)),
    ("bazel", Rule::Fallible(native::bazel_zig::bazel)),
    ("xcode", Rule::Check(platform::ide::xcode)),
    ("visual-studio", Rule::Check(platform::ide::visual_studio)),
    ("mix", Rule::Check(beam::mix)),
    ("mix", Rule::Holding(&[".hex"], beam::hex_package)),
    (
        "elixir-ls",
        Rule::build(
            ".elixir_ls",
            &["mix.exs"],
            &["build/*/lib/*/.mix/"],
            "open the project in the editor again",
        ),
    ),
    ("rebar3", Rule::Check(beam::rebar)),
    (
        "gradle",
        Rule::build(
            ".gradle/buildOutputCleanup",
            jvm::GRADLE_SETTINGS,
            &["cache.properties"],
            "rerun the Gradle build",
        ),
    ),
    // Hashes and history of one Gradle version, never all of `.gradle`.
    (
        "gradle",
        Rule::build(
            ".gradle/*",
            jvm::GRADLE_SETTINGS,
            &["fileHashes/fileHashes.lock"],
            "rerun the Gradle build",
        ),
    ),
    ("lean", Rule::Check(lean::recognize)),
    ("lean", Rule::Check(toolchains::lean)),
    ("rustup", Rule::Check(toolchains::rustup)),
    ("gradle", Rule::Check(toolchains::gradle)),
    ("vscode", Rule::Check(toolchains::vscode)),
    (
        "meson",
        Rule::build(
            "build",
            &["meson.build"],
            &["meson-private/coredata.dat", "build.ninja"],
            native::meson::HINT,
        ),
    ),
    (
        "dune",
        Rule::build("_build", &["dune-project"], &[".db=DUNE-"], "dune build"),
    ),
    (
        "cabal",
        Rule::build(
            "dist-newstyle",
            &["cabal.project", "*.cabal"],
            &["cache/plan.json", "cache/compiler"],
            "cabal build",
        ),
    ),
    (
        "stack",
        Rule::build(
            ".stack-work",
            &["stack.yaml"],
            &["stack.sqlite3=SQLite format 3", "install/"],
            "stack build",
        ),
    ),
    // Stack: a package of a project whose `stack.yaml` lies elsewhere.
    (
        "stack",
        Rule::build(
            ".stack-work",
            &["*.cabal", "package.yaml"],
            &["dist/*/*/stack-project-root"],
            "stack build",
        ),
    ),
    (
        "waf",
        Rule::build(
            "build",
            &["wscript"],
            &["c4che/_cache.py", "c4che/build.config.py"],
            "waf configure build, with the project's options",
        ),
    ),
    // Its cached detection, in `.xmake`, may name files that were in `build`.
    (
        "xmake",
        Rule::build(
            "build",
            &["xmake.lua"],
            &[".objs/", ".deps/"],
            "xmake config --clean, with the project's options, then xmake",
        ),
    ),
    (
        "buck2",
        Rule::cache(
            "buck-out/v2",
            &[".buckconfig"],
            &["CACHEDIR.TAG"],
            "buck2 kill, then buck2 build",
        ),
    ),
    ("python", Rule::Fallible(python::cache::recognize)),
    (
        "maven",
        Rule::Holding(&["maven-status", "maven-archiver"], jvm::maven),
    ),
    ("sbt", Rule::Check(jvm::sbt)),
    ("sbt", Rule::Check(jvm::sbt_meta_build)),
    ("sbt", Rule::Check(jvm::sbt_subproject)),
    ("gradle", Rule::Check(jvm::gradle)),
    ("cmake", Rule::Check(native::cmake::conventional)),
    ("dotnet", Rule::Check(platform::dotnet::obj)),
    ("dotnet", Rule::Check(platform::dotnet::classic_obj)),
    ("dotnet", Rule::Check(platform::dotnet::bin)),
    (
        "dotnet",
        Rule::Holding(&[".signature.p7s"], platform::dotnet::package),
    ),
    // SwiftPM: a build database marks a cache, before the build-output check.
    (
        "swift",
        Rule::cache(".build", &["Package.swift"], &["build.db"], "swift build"),
    ),
    // SwiftPM 6 with the Swift Build system keeps its database under `out/`.
    (
        "swift",
        Rule::cache(
            ".build",
            &["Package.swift"],
            &[
                "workspace-state.json",
                "manifest.pif",
                "out/Intermediates.noindex/XCBuildData/build.db",
            ],
            "swift build",
        ),
    ),
    (
        "swift",
        Rule::build(
            ".build",
            &["Package.swift"],
            &["workspace-state.json", "debug.yaml"],
            "swift build",
        ),
    ),
    (
        "autoconf",
        Rule::cache(
            "autom4te.cache",
            &["configure.ac", "configure.in"],
            &["requests"],
            "autoreconf with the project's options",
        ),
    ),
    ("libtool", Rule::Check(native::libtool::recognize)),
    ("node", Rule::Fallible(javascript::node::recognize)),
    ("node", Rule::Fallible(javascript::install::recognize)),
    // Nitro, also under Nuxt, SolidStart and TanStack Start.
    (
        "node",
        Rule::cache(
            ".output",
            &[
                "nuxt.config.ts",
                "nuxt.config.js",
                "nuxt.config.mjs",
                "nitro.config.ts",
                "nitro.config.js",
                "nitro.config.mjs",
                "app.config.ts",
                "app.config.js",
                "vite.config.ts",
                "vite.config.js",
                "vite.config.mjs",
            ],
            &["nitro.json={\n  \"date\": \""],
            "rerun the Nitro, Nuxt, SolidStart or TanStack Start build",
        ),
    ),
    (
        "node",
        Rule::build(
            ".vitepress/dist",
            &[
                ".vitepress/config.ts",
                ".vitepress/config.mts",
                ".vitepress/config.js",
                ".vitepress/config.mjs",
                ".vitepress/config/index.ts",
                ".vitepress/config/index.mts",
                ".vitepress/config/index.js",
                ".vitepress/config/index.mjs",
            ],
            &["hashmap.json={\"", "404.html", "assets/"],
            "vitepress build",
        ),
    ),
    // `astro build` empties it first. With an adapter, pages lie in `client/`.
    (
        "node",
        Rule::build("dist", ASTRO, &["_astro/"], "astro build"),
    ),
    (
        "node",
        Rule::build(
            "dist",
            ASTRO,
            &["client/_astro/", "server/entry.mjs"],
            "astro build",
        ),
    ),
    (
        "node",
        Rule::build(
            "storybook-static",
            &[
                ".storybook/main.ts",
                ".storybook/main.js",
                ".storybook/main.mjs",
                ".storybook/main.cjs",
                ".storybook/main.mts",
            ],
            &["index.json={\"v\":", "iframe.html", "sb-manager/"],
            "storybook build",
        ),
    ),
    (
        "node",
        Rule::cache(
            ".cache",
            &["gatsby-config.ts", "gatsby-config.js", "gatsby-config.mjs"],
            &["redux/redux.rest.state", "caches-lmdb/data.mdb"],
            "gatsby build",
        ),
    ),
    (
        "node",
        Rule::build(
            "build",
            &[
                "react-router.config.ts",
                "react-router.config.js",
                "react-router.config.mjs",
            ],
            &["client/assets/*.js=window.__reactRouterManifest="],
            "react-router build",
        ),
    ),
    (
        "node",
        Rule::cache(
            ".moon/cache",
            &[".moon/workspace.yml", ".moon/workspace.pkl"],
            &[
                "CACHEDIR.TAG=Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by moon.",
            ],
            "rerun the moon tasks",
        ),
    ),
    (
        "node",
        Rule::cache(
            ".wireit",
            &["package.json"],
            &["*/fingerprint={\"fullyTracked\":"],
            "rerun the wireit scripts",
        ),
    ),
    (
        "node",
        Rule::build(
            ".serverless",
            &[
                "serverless.yml",
                "serverless.yaml",
                "serverless.ts",
                "serverless.js",
                "serverless.json",
            ],
            &[
                "serverless-state.json={\n  \"service\": {",
                "cloudformation-template-update-stack.json",
            ],
            "serverless package",
        ),
    ),
    (
        "node",
        Rule::cache(
            ".docusaurus",
            javascript::node::DOCUSAURUS,
            &[
                "docusaurus.config.mjs=/*\n * AUTOGENERATED - DON'T EDIT",
                "site-metadata.json",
            ],
            "docusaurus build or docusaurus start",
        ),
    ),
    // The components of SST and their packages. State, in the user's home or in S3, and the
    // name of the stage lie elsewhere.
    (
        "node",
        Rule::cache(
            ".sst/platform",
            &["sst.config.ts"],
            &["version", "config.d.ts", "src/components/", "functions/"],
            "sst install",
        ),
    ),
    // A pnpm store inside the project: pnpm 11 and later, 10, 8 and 9.
    (
        "node",
        Rule::cache(
            ".pnpm-store",
            &["pnpm-lock.yaml"],
            &["v11/files/", "v11/index.db=SQLite format 3"],
            "pnpm install --frozen-lockfile",
        ),
    ),
    (
        "node",
        Rule::cache(
            ".pnpm-store",
            &["pnpm-lock.yaml"],
            &["v10/files/", "v10/index/*/*.json"],
            "pnpm install --frozen-lockfile",
        ),
    ),
    (
        "node",
        Rule::cache(
            ".pnpm-store",
            &["pnpm-lock.yaml"],
            &["v3/files/*/*-index.json"],
            "pnpm install --frozen-lockfile",
        ),
    ),
    // tox, before the rule that claims every virtualenv.
    ("python", Rule::Check(python::tools::recognize)),
    ("python", Rule::Fallible(python::recognize)),
    ("python", Rule::Holding(&["pyvenv.cfg"], python::virtualenv)),
    ("go", Rule::Check(go::vendor)),
    ("go", Rule::Holding(&["cache"], go::module_cache)),
    ("go", Rule::Holding(&["trim.txt"], go::build_cache)),
    ("bloop", Rule::Check(table::bloop)),
    ("sam", Rule::Check(table::sam)),
    (
        "cdk",
        Rule::cache(
            "cdk.out",
            &["cdk.json"],
            &["cdk.out", "manifest.json"],
            "cdk synth",
        ),
    ),
    (
        "platformio",
        Rule::cache(
            ".pio/build",
            &["platformio.ini"],
            &["project.checksum"],
            "pio run",
        ),
    ),
    (
        "vcpkg",
        Rule::cache(
            "vcpkg_installed",
            &["vcpkg.json"],
            &["vcpkg/manifest-info.json", "vcpkg/status"],
            "vcpkg install (slow without a binary cache)",
        ),
    ),
    ("vcpkg", Rule::Check(native::vcpkg::recognize)),
    ("verilator", Rule::Check(native::verilator::recognize)),
    ("clangd", Rule::Check(table::clangd)),
    (
        "mdbook",
        Rule::build(
            "book",
            &["book.toml"],
            &[
                ".nojekyll=This file makes sure that Github Pages doesn't process mdBook's output.",
                "index.html",
            ],
            "mdbook build",
        ),
    ),
    ("hugo", Rule::Check(table::hugo)),
    ("cocoapods", Rule::Check(cocoapods::recognize)),
    ("pixi", Rule::Check(pixi::recognize)),
    (
        "snakemake",
        Rule::Holding(&["conda-meta"], python::tools::snakemake),
    ),
    ("pyinstaller", Rule::Check(python::build::pyinstaller)),
    ("dbt", Rule::Check(python::build::dbt)),
    ("setuptools", Rule::Check(python::build::setuptools)),
    ("coverage", Rule::Check(python::build::htmlcov)),
    // `mkdocs build` empties it first.
    (
        "mkdocs",
        Rule::build(
            "site",
            &["mkdocs.yml", "mkdocs.yaml"],
            &[
                "search/search_index.json={\"config\":{\"",
                "404.html",
                "sitemap.xml",
            ],
            "mkdocs build",
        ),
    ),
    // After Pixi and Snakemake, whose environments are Conda's too.
    ("python", Rule::Holding(&["conda-meta"], python::conda)),
    ("sphinx", Rule::Check(sphinx::recognize)),
    ("ruby", Rule::Check(bundler::recognize)),
    ("dart", Rule::Check(dart::recognize)),
    ("esp-idf", Rule::Check(esp_idf::recognize)),
    ("godot", Rule::Check(godot::recognize)),
    ("unity", Rule::Check(unity::recognize)),
    ("unreal", Rule::Check(table::unreal)),
    // Vivado clears its cache itself when a newer version opens the project.
    (
        "vivado",
        Rule::cache(
            "*.cache",
            &["*.xpr"],
            &["wt/project.wpc"],
            "open the project in Vivado, which synthesizes its IP again",
        ),
    ),
    (
        "shadow-cljs",
        Rule::build(
            ".shadow-cljs",
            &["shadow-cljs.edn"],
            &["jar-manifest/*.manifest", "builds/"],
            "shadow-cljs compile <build>",
        ),
    ),
    ("fpm", Rule::Check(table::fpm)),
    (
        "leiningen",
        Rule::build(
            "target",
            &["project.clj"],
            &["stale/leiningen.core.classpath.extract-native-dependencies"],
            "lein compile or lein uberjar",
        ),
    ),
    (
        "rescript",
        Rule::build(
            "lib/bs",
            &["rescript.json", "bsconfig.json"],
            &["compiler-info.json"],
            "rescript build",
        ),
    ),
    // ReScript 11 and earlier, which builds with Ninja.
    (
        "rescript",
        Rule::build(
            "lib/bs",
            &["rescript.json", "bsconfig.json"],
            &[".bsbuild", ".sourcedirs.json"],
            "rescript build",
        ),
    ),
    (
        "rescript",
        Rule::build(
            "lib/ocaml",
            &["rescript.json", "bsconfig.json"],
            &["*.cmj"],
            "rescript build",
        ),
    ),
    ("purescript", Rule::Check(purescript::recognize)),
    (
        "hardhat",
        Rule::Holding(&["build-info"], solidity::hardhat_artifacts),
    ),
    (
        "hardhat",
        Rule::Holding(
            &["solidity-files-cache.json", "compile-cache.json"],
            solidity::hardhat_cache,
        ),
    ),
    (
        "foundry",
        Rule::Holding(&["build-info"], solidity::foundry_out),
    ),
    (
        "foundry",
        Rule::Holding(&["solidity-files-cache.json"], solidity::foundry_cache),
    ),
    (
        "mill",
        Rule::build(
            "out",
            &["build.mill", "build.sc"],
            &["mill-profile.json", "mill-chrome-profile.json"],
            "mill __.compile",
        ),
    ),
    (
        "gleam",
        Rule::cache(
            "build",
            &["gleam.toml"],
            &["packages/packages.toml=[packages]"],
            "gleam build",
        ),
    ),
    ("elm", Rule::Check(table::elm)),
    (
        "r",
        Rule::cache(
            "*.Rcheck",
            &["DESCRIPTION"],
            &["00check.log"],
            "R CMD check",
        ),
    ),
];

const ASTRO: &[&str] = &[
    "astro.config.mjs",
    "astro.config.ts",
    "astro.config.js",
    "astro.config.mts",
    "astro.config.cjs",
];

/// Exact filenames that mark a project; a nested one protects build output.
pub(super) const PROJECT_MANIFESTS: &[&str] = &[
    // Rust, PHP, Julia, Terraform, pre-commit
    "Cargo.toml",
    "composer.json",
    "Project.toml",
    "JuliaProject.toml",
    ".terraform.lock.hcl",
    ".pre-commit-config.yaml",
    // Bazel, Zig, Xcode
    "MODULE.bazel",
    "REPO.bazel",
    "WORKSPACE.bazel",
    "WORKSPACE",
    "build.zig",
    "build.zig.zon",
    "project.pbxproj",
    "contents.xcworkspacedata",
    // Meson, OCaml, Gradle, Haskell, Lean, Elixir/Erlang, Clojure, SCons, Ant, Waf
    "meson.build",
    "dune-project",
    "settings.gradle",
    "settings.gradle.kts",
    "cabal.project",
    "stack.yaml",
    "lakefile.lean",
    "lakefile.toml",
    "mix.exs",
    "rebar.config",
    "deps.edn",
    "project.clj",
    "SConstruct",
    "build.xml",
    "wscript",
    // Hpack for Stack, xmake, Buck2
    "package.yaml",
    "xmake.lua",
    ".buckconfig",
    // JVM, CMake, Swift, Autoconf, Make
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "build.sbt",
    "CMakeLists.txt",
    "Package.swift",
    "configure.ac",
    "configure.in",
    "Makefile",
    "makefile",
    "GNUmakefile",
    // Node, Deno, Python, Go, Ruby, Dart, R
    "package.json",
    "deno.json",
    "deno.jsonc",
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "go.mod",
    "Gemfile",
    "pubspec.yaml",
    "DESCRIPTION",
    // CocoaPods, AWS CDK, Pixi, PlatformIO, vcpkg
    "Podfile",
    "cdk.json",
    "pixi.toml",
    "platformio.ini",
    "vcpkg.json",
    // PureScript, shadow-cljs, fpm, ReScript, Gleam, Elm, mdBook. Mill copies its own into `out/`.
    "spago.yaml",
    "spago.dhall",
    "shadow-cljs.edn",
    "fpm.toml",
    "rescript.json",
    "bsconfig.json",
    "gleam.toml",
    "elm.json",
    "book.toml",
    // Snakemake, Godot, Unity, Serverless Framework, Foundry
    "Snakefile",
    "project.godot",
    "ProjectVersion.txt",
    "serverless.yml",
    "serverless.yaml",
    "foundry.toml",
    // dbt, MkDocs
    "dbt_project.yml",
    "mkdocs.yml",
    "mkdocs.yaml",
    // Hugo, whose older `config.toml` could be anything
    "hugo.toml",
    "hugo.yaml",
    "hugo.json",
];
