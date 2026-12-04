//! CLI regression tests for filesystem and repository boundaries.

use std::{fs, process::Command};
use tempfile::tempdir;

mod common;
use common::{cargo_project, git, ok, purgo, run};

fn assert_protected(command: &mut Command) {
    assert!(ok(command).contains("0 candidates"));
}

#[test]
fn protects_bare_repositories() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    cargo_project(root);
    git(root, &["init", "--bare", "target/archive"]);
    assert_protected(&mut purgo("scan", root, &[]));
    assert!(
        !run("scan", &root.join("target/archive/objects"), &[])
            .status
            .success()
    );
}

#[test]
fn clears_git_index_overrides_and_checks_enclosing_indexes() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let nested = root.join("nested");
    cargo_project(&nested);
    git(root, &["init"]);
    git(root, &["add", "nested/target/.rustc_info.json"]);
    git(&nested, &["init"]);
    fs::write(nested.join(".gitignore"), "/target/\n").unwrap();

    assert_protected(purgo("scan", &nested, &[]).env("GIT_INDEX_FILE", root.join("missing-index")));
}

#[cfg(unix)]
#[test]
fn dotnet_requires_a_regular_project_file() {
    use std::os::unix::fs::symlink;

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("obj")).unwrap();
    fs::write(root.join("obj/project.assets.json"), "{}").unwrap();
    symlink("obj/project.assets.json", root.join("fake.csproj")).unwrap();
    assert_protected(&mut purgo("scan", root, &[]));
}
