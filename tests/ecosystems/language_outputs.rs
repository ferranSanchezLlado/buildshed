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
