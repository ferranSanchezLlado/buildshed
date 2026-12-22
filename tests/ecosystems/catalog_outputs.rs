use crate::common::{candidates, clean, write};
use std::{fs, path::Path};

#[test]
fn mix_builds_are_app_scoped_not_shared_build_root_candidates() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("mix.exs"),
        "defmodule Example.MixProject do end",
    )
    .unwrap();
    let app = root.path().join("_build/dev/lib/example");
    fs::create_dir_all(app.join(".mix")).unwrap();
    fs::create_dir_all(app.join("ebin")).unwrap();
    fs::write(app.join(".mix/compile.elixir"), "manifest").unwrap();
    fs::write(app.join("ebin/example.app"), "application descriptor").unwrap();
    fs::write(app.join("ebin/Elixir.Example.beam"), b"FOR1\0\0\0\0BEAM").unwrap();

    clean(root.path());
    assert!(!app.exists());
    assert!(root.path().join("_build").is_dir());
}

#[test]
fn rebar_cleans_only_modules_reproducible_from_project_sources() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path();
    let ebin = project.join("_build/default/lib/demo/ebin");
    fs::create_dir_all(&ebin).unwrap();
    fs::create_dir(project.join("src")).unwrap();
    fs::write(project.join("rebar.config"), "[] .").unwrap();
    fs::write(ebin.join("demo.app"), "{application,demo,[]}.").unwrap();
    fs::write(project.join("src/demo.app.src"), "{application,demo,[]}.").unwrap();
    fs::write(ebin.join("demo.beam"), b"FOR1\0\0\0\x04BEAM").unwrap();
    clean(project);
    assert!(ebin.exists());
    fs::write(project.join("src/demo.erl"), "-module(demo).").unwrap();
    clean(&project.join("_build"));
    assert!(ebin.exists());
    clean(project);
    assert!(!ebin.exists());
    assert!(project.join("src/demo.erl").is_file());
}

#[test]
fn go_itself_and_its_module_cache_keep_their_vendored_packages() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let vendored = |module: &str| {
        write(&root.join(module).join("go.mod"), "module std\n");
        write(&root.join(module).join("vendor/modules.txt"), "");
    };
    for module in [
        "app",
        "sdk/src",
        "sdk/src/cmd",
        "sdk/src/cmd/compile/internal/ssa/_gen",
        ".go/pkg/mod/example.org/app@v1.0.0",
    ] {
        vendored(module);
    }
    assert_eq!(candidates(root).len(), 5);
    write(&root.join("sdk/src/unsafe/unsafe.go"), "package unsafe\n");
    fs::create_dir_all(root.join(".go/pkg/mod/cache/download")).unwrap();
    assert_eq!(candidates(root), [Path::new("app/vendor")]);
    assert!(candidates(&root.join("sdk/src/cmd")).is_empty());
}
