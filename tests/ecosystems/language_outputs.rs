use crate::common::{candidates, write};
use std::{fs, path::Path};

/// An output, its manifest, and what real builds leave in the output.
const OUTPUTS: &[(&str, &str, &[&str])] = &[
    (
        "dist-newstyle",
        "splitmix.cabal",
        &["cache/plan.json", "cache/compiler"],
    ),
    (
        ".stack-work",
        "stack.yaml",
        &[
            "stack.sqlite3=SQLite format 3\0",
            "install/aarch64-linux/74ce37ce/9.6.6/bin/ghcid",
        ],
    ),
    (
        ".stack-work",
        "splitmix.cabal",
        &["dist/aarch64-linux/ghc-9.6.6/stack-project-root"],
    ),
    (
        ".shadow-cljs",
        "shadow-cljs.edn",
        &[
            "jar-manifest/gson-2.9.1.jar.02cc2131.manifest",
            "builds/app/dev/shadow-js/index.json.transit",
        ],
    ),
    (
        "build/gfortran_F2FD56C91CDC4A66",
        "fpm.toml",
        &["json-fortran/src_json_kinds.F90.o.digest"],
    ),
    (
        "target",
        "project.clj",
        &["stale/leiningen.core.classpath.extract-native-dependencies"],
    ),
    ("lib/bs", "rescript.json", &["compiler-info.json"]),
    (
        "lib/bs",
        "bsconfig.json",
        &[".bsbuild", ".sourcedirs.json", ".ninja_log"],
    ),
    ("lib/ocaml", "rescript.json", &["Main.cmj", "Main.res"]),
    (
        "out",
        "build.mill",
        &[
            "mill-profile.json",
            "mill-chrome-profile.json",
            "mill-build/generatedScriptSources.dest/wrapped/build_/build.mill",
        ],
    ),
    (
        "build",
        "gleam.toml",
        &[
            "packages/packages.toml=[packages]\n",
            "packages/gleeunit/gleam.toml",
        ],
    ),
    (
        "elm-stuff",
        "elm.json",
        &["0.19.3/d.dat", "0.19.3/i.dat", "0.19.3/o.dat"],
    ),
    (
        ".gradle/9.9.4",
        "settings.gradle.kts",
        &["fileHashes/fileHashes.lock", "gc.properties"],
    ),
    (
        ".dart_tool",
        "pubspec.yaml",
        &["pub/workspace_ref.json", "build/generated/a.g.dart"],
    ),
    (
        "docs/.jekyll-cache",
        "Gemfile",
        &[
            ".gitignore",
            "Jekyll/Cache/Jekyll--Cache/b7/9606fb",
            "../_config.yml",
        ],
    ),
    (
        "output",
        "spago.yaml",
        &[
            "cache-db.json",
            r#"package.json={"type":"module"}"#,
            "Prim/docs.json",
            "Routing.Hash/externs.cbor",
            "Routing.Hash/foreign.js",
        ],
    ),
    (
        ".pnpm-store",
        "pnpm-lock.yaml",
        &[
            "v11/index.db=SQLite format 3\0",
            "v11/files/59/73b9b4cb646dc9d9af",
        ],
    ),
    (
        ".pnpm-store",
        "pnpm-lock.yaml",
        &[
            "v10/files/00/1d9d2ff0fb2b7f71",
            "v10/index/59/73b9b4cb646dc9d9af-ms@2.1.3.json",
        ],
    ),
    (
        ".pnpm-store",
        "pnpm-lock.yaml",
        &["v3/files/59/73b9b4cb646dc9d9af-index.json"],
    ),
    (
        ".output",
        "nuxt.config.ts",
        &[
            "nitro.json={\n  \"date\": \"2026-12-22T18:12:15.126Z\",\n",
            "server/package.json",
            "public/robots.txt",
        ],
    ),
    (
        "docs/.vitepress/dist",
        "docs/.vitepress/config.mts",
        &[
            "hashmap.json={\"index.md\":\"BWGbnTrJ\"}",
            "404.html",
            "assets/style.css",
        ],
    ),
    (
        "website/build",
        "website/docusaurus.config.js",
        &["404.html=<!doctype html><meta name=generator content=\"Docusaurus v3.10.2\">"],
    ),
    (
        "storybook-static",
        ".storybook/main.ts",
        &[
            "index.json={\"v\":5,\"entries\":{}}",
            "iframe.html",
            "sb-manager/runtime.js",
        ],
    ),
    (
        ".cache",
        "gatsby-config.js",
        &["redux/redux.rest.state", "caches-lmdb/data.mdb"],
    ),
    (
        "build",
        "react-router.config.ts",
        &[
            "client/assets/entry.client-CQYaXL0H.js=import",
            "client/assets/manifest-1f2e3d4c.js=window.__reactRouterManifest={",
            "server/index.js",
        ],
    ),
    (
        ".moon/cache",
        ".moon/workspace.yml",
        &[
            "CACHEDIR.TAG=Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by moon.\n",
        ],
    ),
    (
        ".wireit",
        "package.json",
        &["6275696c64/fingerprint={\"fullyTracked\":true,"],
    ),
    (
        ".serverless",
        "serverless.yml",
        &[
            "serverless-state.json={\n  \"service\": {\n",
            "cloudformation-template-update-stack.json",
            "api.zip",
        ],
    ),
];

#[test]
fn real_layouts_match_only_beside_their_manifest() {
    for &(output, manifest, files) in OUTPUTS {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join(manifest), "");
        for file in files {
            let (file, text) = file.split_once('=').unwrap_or((file, ""));
            write(&root.join(output).join(file), text);
        }
        assert_eq!(candidates(root), [Path::new(output)], "{manifest}");
        fs::rename(root.join(manifest), root.join("other.txt")).unwrap();
        assert!(candidates(root).is_empty(), "{output}");
    }
}

#[test]
fn what_lies_beside_an_output_stays() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for path in [
        "fpm.toml",
        "build/cache.toml",
        "build/dependencies/toml-f/src/tomlf.f90",
        "build/dependencies/toml-f/tomlf.f90.o.digest",
        "rescript.json",
        "lib/helpers/index.js",
        "stack.yaml",
        ".stack-work/install/notes.txt",
        ".stack-work/stack.sqlite3",
    ] {
        write(&root.join(path), "");
    }
    assert!(candidates(root).is_empty());
}

#[test]
fn purescript_output_stays_with_anything_the_compiler_did_not_write() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let output = root.join("output");
    write(&root.join("spago.yaml"), "");
    write(&output.join("cache-db.json"), "{}");
    write(&output.join("package.json"), r#"{"type":"module"}"#);
    write(&output.join("Main/externs.cbor"), "");
    for foreign in ["index.html", "site/index.html"] {
        write(&output.join(foreign), "");
        assert!(candidates(root).is_empty(), "{foreign}");
        fs::remove_file(output.join(foreign)).unwrap();
        let _ = fs::remove_dir(output.join("site"));
    }
    assert_eq!(candidates(root), [Path::new("output")]);
    write(
        &output.join("package.json"),
        r#"{"type":"module","name":"site"}"#,
    );
    assert!(candidates(root).is_empty());
}
