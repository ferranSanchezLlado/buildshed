//! Exercise age-gated checkout removal against real Git worktree registrations.

use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn git(cwd: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

fn run(root: &Path, action: &str, include_recent: bool) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_purgo"));
    command.arg(action).arg(root);
    if include_recent {
        command.args(["--older-than-days", "0"]);
    }
    let output = command.output().unwrap();
    (
        output.status.success(),
        String::from_utf8(output.stdout).unwrap(),
    )
}

fn run_from(cwd: &Path, root: &Path, action: &str, include_recent: bool) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_purgo"));
    command.current_dir(cwd).arg(action).arg(root);
    if include_recent {
        command.args(["--older-than-days", "0"]);
    }
    let output = command.output().unwrap();
    (
        output.status.success(),
        String::from_utf8(output.stdout).unwrap(),
    )
}

fn repo(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-b", "main"]);
    git(path, &["config", "user.email", "test@example.com"]);
    git(path, &["config", "user.name", "Test"]);
    fs::write(path.join("tracked"), "base").unwrap();
    git(path, &["add", "tracked"]);
    git(path, &["commit", "-m", "initial"]);
}

fn linked(main: &Path, path: &Path, branch: &str) {
    git(
        main,
        &["worktree", "add", "-b", branch, path.to_str().unwrap()],
    );
}

#[test]
fn keep_marker_in_a_clean_branch_prevents_worktree_removal() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let main = root.join("main");
    let checkout = root.join("linked");
    repo(&main);
    linked(&main, &checkout, "topic");
    fs::create_dir(checkout.join("config")).unwrap();
    fs::write(checkout.join("config/.purgokeep"), "").unwrap();
    git(&checkout, &["add", "config"]);
    git(&checkout, &["commit", "-m", "keep this checkout"]);
    let (ok, report) = run(root, "scan", true);
    assert!(ok && report.contains("[keep marker]"), "{report}");
    assert!(run(root, "clean", true).0);
    assert!(checkout.join(".git").exists());
}

#[test]
fn default_cutoff_keeps_recent_checkout_and_clean_keeps_branch() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main checkout");
    let checkout = root.join("linked checkout with spaces");
    repo(&main);
    linked(&main, &checkout, "keep-branch");

    let (ok, report) = run(&root, "scan", true);
    assert!(ok, "{report}");
    assert!(report.contains("WORKTREE"), "{report}");
    assert!(checkout.join(".git").exists());

    let (ok, _) = run(&root, "clean", false);
    assert!(ok);
    assert!(checkout.exists());

    let (ok, _) = run(&root, "clean", true);
    assert!(ok);
    assert!(!checkout.exists());
    let branches = Command::new("git")
        .current_dir(&main)
        .args(["branch", "--list", "keep-branch"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8(branches.stdout)
            .unwrap()
            .contains("keep-branch")
    );
    let worktrees = Command::new("git")
        .current_dir(&main)
        .args(["worktree", "list", "--porcelain"])
        .output()
        .unwrap();
    assert!(worktrees.status.success());
    assert!(
        !String::from_utf8(worktrees.stdout)
            .unwrap()
            .contains(checkout.to_str().unwrap())
    );
    let recreated = root.join("recreated checkout");
    git(
        &main,
        &[
            "worktree",
            "add",
            recreated.to_str().unwrap(),
            "keep-branch",
        ],
    );
    assert_eq!(
        fs::read_to_string(recreated.join("tracked")).unwrap(),
        "base"
    );
    assert!(main.join("tracked").exists());
    let (ok, _) = run(&root, "clean", true);
    assert!(ok);
}

#[test]
fn dirty_staged_untracked_and_ignored_worktrees_are_preserved() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main checkout");
    repo(&main);
    fs::write(main.join(".git/info/exclude"), "ignored-file\n").unwrap();
    for (name, branch) in [
        ("dirty", "dirty"),
        ("staged", "staged"),
        ("untracked", "untracked"),
        ("ignored", "ignored"),
    ] {
        let path = root.join(name);
        linked(&main, &path, branch);
        match name {
            "dirty" => fs::write(path.join("tracked"), "changed").unwrap(),
            "staged" => {
                fs::write(path.join("tracked"), "staged").unwrap();
                git(&path, &["add", "tracked"]);
            }
            "untracked" => fs::write(path.join("new-file"), "keep").unwrap(),
            "ignored" => {
                fs::write(path.join("ignored-file"), "keep").unwrap();
                let ignored = Command::new("git")
                    .current_dir(&path)
                    .args(["ls-files", "--others", "--ignored", "--exclude-standard"])
                    .output()
                    .unwrap();
                assert!(ignored.status.success());
                assert!(
                    String::from_utf8(ignored.stdout)
                        .unwrap()
                        .lines()
                        .any(|line| line == "ignored-file")
                );
            }
            _ => unreachable!(),
        }
    }
    let (ok, _) = run(&root, "clean", true);
    assert!(ok);
    for name in ["dirty", "staged", "untracked", "ignored"] {
        assert!(root.join(name).exists(), "{name}");
    }
}

#[test]
fn running_from_a_linked_checkout_does_not_delete_the_current_checkout() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main");
    let current = root.join("current checkout");
    repo(&main);
    linked(&main, &current, "current-branch");

    let (ok, _) = run_from(&current, &root, "clean", true);
    assert!(ok);
    assert!(current.exists());
    assert!(current.join("tracked").exists());
}

#[test]
fn removes_external_checkout_but_keeps_locked_detached_and_main() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main checkout");
    let outside = temp.path().join("outside");
    repo(&main);
    let detached = root.join("detached");
    linked(&main, &detached, "detached-temp");
    git(&detached, &["checkout", "--detach"]);
    let locked = root.join("locked");
    linked(&main, &locked, "locked-temp");
    git(&main, &["worktree", "lock", locked.to_str().unwrap()]);
    linked(&main, &outside, "outside-temp");

    let (ok, _) = run(&root, "clean", true);
    assert!(ok);
    assert!(detached.exists());
    assert!(locked.exists());
    assert!(!outside.exists());
    assert!(main.exists());
    let (ok, _) = run(&main, "clean", true);
    assert!(ok);
    assert!(main.exists());
}

#[test]
fn main_checkout_outside_root_does_not_make_root_eligible() {
    let temp = tempdir().unwrap();
    let main = temp.path().join("main");
    let root = temp.path().join("archive");
    repo(&main);
    fs::create_dir(&root).unwrap();
    let checkout = root.join("linked checkout");
    linked(&main, &checkout, "inside-root");
    let (ok, _) = run(&root, "clean", true);
    assert!(ok);
    assert!(checkout.join("tracked").exists());
    assert!(main.exists());
}

#[test]
fn nested_untracked_repository_and_intent_to_add_index_are_preserved() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main checkout");
    repo(&main);
    let nested_repo = root.join("nested repository");
    linked(&main, &nested_repo, "nested-temp");
    fs::create_dir(nested_repo.join("vendor")).unwrap();
    git(&nested_repo, &["init", "vendor"]);

    let flagged = root.join("intent to add");
    linked(&main, &flagged, "intent-temp");
    fs::write(flagged.join("tracked"), "intent").unwrap();
    git(&flagged, &["add", "--intent-to-add", "tracked"]);

    let (ok, _) = run(&root, "clean", true);
    assert!(ok);
    assert!(nested_repo.exists());
    assert!(flagged.exists());
}
