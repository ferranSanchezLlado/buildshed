//! Git protection: outputs must be ignored and untracked, and repository
//! metadata is never a candidate.

use crate::common::{
    buildshed, cargo_project, git, linked, ok, repo, run, run_ok, scan_json, write,
};
use std::{
    env::{join_paths, split_paths},
    fs,
    path::PathBuf,
};
use tempfile::tempdir;

#[test]
fn output_must_be_ignored_untracked_and_free_of_nested_checkouts() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    cargo_project(root);
    git(root, &["init"]);
    let scan = || run_ok("scan", root, &["-v"]);
    assert!(scan().contains("[not ignored by Git]"));
    fs::write(root.join(".gitignore"), "/target/\n").unwrap();
    assert!(scan().contains("1 candidate,"));
    fs::create_dir(root.join("target/release/.git")).unwrap();
    assert!(scan().contains("[contains version control metadata]"));
    fs::remove_dir(root.join("target/release/.git")).unwrap();
    git(root, &["add", "-f", "target/release/app"]);
    assert!(scan().contains("[tracked by Git]"));
}

#[test]
fn bare_repository_inside_output_protects_it() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    cargo_project(root);
    git(root, &["init", "--bare", "target/archive"]);
    assert!(run_ok("scan", root, &[]).contains("0 candidates"));
    assert!(
        !run("scan", &root.join("target/archive/objects"), &[])
            .status
            .success()
    );
}

#[test]
fn git_index_override_is_cleared_and_enclosing_indexes_are_checked() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let nested = root.join("nested");
    cargo_project(&nested);
    git(root, &["init"]);
    git(root, &["add", "nested/target/.rustc_info.json"]);
    git(&nested, &["init"]);
    fs::write(nested.join(".gitignore"), "/target/\n").unwrap();

    let report =
        ok(buildshed("scan", &nested, &[]).env("GIT_INDEX_FILE", root.join("missing-index")));
    assert!(report.contains("0 candidates"), "{report}");
}

#[test]
fn malformed_git_pointer_preserves_subtree_and_allows_scan_to_finish() {
    let tmp = tempdir().unwrap();
    let project = tmp.path().join("broken");
    fs::write(tmp.path().join(".DS_Store"), "review first").unwrap();
    write(&project.join("Cargo.toml"), "");
    write(&project.join("target/.rustc_info.json"), "{}");
    fs::write(project.join(".git"), "invalid pointer").unwrap();
    let rows = scan_json(tmp.path(), &[]);
    assert!(rows.iter().any(|r| r["type"] == "review"));
    assert_eq!(rows.last().unwrap()["type"], "summary");
    assert_eq!(rows.last().unwrap()["candidates"], 0);
    assert!(project.join("target/.rustc_info.json").is_file());
}

#[test]
fn colocated_jujutsu_workspace_protects_ignored_outputs_and_metadata() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_project(root);
    cargo_project(&root.join(".jj"));
    git(root, &["init", "-q"]);
    fs::write(root.join(".gitignore"), "/target/\n").unwrap();
    let report = run_ok("clean", root, &["--verbose"]);
    assert!(report.contains("PROTECTED") && report.contains("Nothing to clean."));
    assert!(root.join("target/release/app").exists());
    assert!(root.join(".jj/target/release/app").exists());
}

#[test]
fn a_commit_without_an_index_protects_ignored_outputs() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    repo(root);
    cargo_project(root);
    fs::write(root.join(".gitignore"), "/target/\n").unwrap();
    assert!(run_ok("scan", root, &[]).contains("1 candidate,"));
    git(root, &["add", "-f", "target"]);
    git(root, &["commit", "-m", "target"]);
    fs::remove_file(root.join(".git/index")).unwrap();
    assert!(run_ok("clean", root, &[]).contains("Nothing to clean."));
    // A branch that cannot be read does not make the repository a new one.
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/lost\n").unwrap();
    assert!(run_ok("clean", root, &[]).contains("Nothing to clean."));
    // Neither do objects that a backup skipped: the branch still names one.
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::remove_dir_all(root.join(".git/objects")).unwrap();
    fs::create_dir(root.join(".git/objects")).unwrap();
    assert!(run_ok("clean", root, &[]).contains("Nothing to clean."));
    // Without any branch, a detached HEAD does.
    let main = root.join(".git/refs/heads/main");
    fs::rename(main, root.join(".git/HEAD")).unwrap();
    assert!(run_ok("clean", root, &[]).contains("Nothing to clean."));
    assert!(root.join("target/release/app").exists());
}

#[test]
fn a_partial_clone_runs_no_command_to_fetch_what_it_lacks() {
    let tmp = tempdir().unwrap();
    let main = tmp.path().join("main");
    repo(&main);
    linked(&main, &tmp.path().join("worktree"), "topic");
    for (key, value) in [
        ("core.repositoryFormatVersion", "1"),
        ("extensions.partialClone", "origin"),
        ("remote.origin.promisor", "true"),
        ("remote.origin.url", "ext::git init fetched"),
        ("protocol.ext.allow", "always"),
    ] {
        git(&main, &["config", key, value]);
    }
    let tree = git(&main, &["rev-parse", "HEAD^{tree}"]);
    let (dir, name) = tree.trim().split_at(2);
    fs::remove_file(main.join(".git/objects").join(dir).join(name)).unwrap();
    assert!(run_ok("scan", tmp.path(), &[]).contains("0 candidates"));
    for dir in ["main", "worktree"] {
        assert!(!tmp.path().join(dir).join("fetched").exists(), "{dir}");
    }
}

#[test]
fn no_git_in_the_scanned_tree_is_run() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    cargo_project(root);
    git(root, &["init"]);
    fs::write(root.join(".gitignore"), "/target/\n").unwrap();
    let planted = root.join(format!("git{}", std::env::consts::EXE_SUFFIX));
    // Not a program on Windows, where running it would fail.
    fs::write(&planted, "#!/bin/sh\ntouch invoked\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&planted, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = std::env::var_os("PATH").unwrap();
    let path = [PathBuf::from(".")].into_iter().chain(split_paths(&path));
    for (path, found) in [(join_paths(path).unwrap(), true), (".".into(), false)] {
        let mut scan = buildshed("scan", root, &[]);
        let output = scan.current_dir(root).env("PATH", path).output().unwrap();
        let report = String::from_utf8(output.stdout).unwrap();
        assert_eq!(report.contains("1 candidate,"), found, "{report}");
        assert!(!root.join("invoked").exists());
    }
}
