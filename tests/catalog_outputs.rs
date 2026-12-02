use std::{fs, process::Command};

fn clean(root: &std::path::Path) {
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg("clean")
        .arg(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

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
