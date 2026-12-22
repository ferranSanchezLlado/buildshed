//! Narrowing a run with `--only` tools and explicit `--candidate` paths.

use crate::common::{
    candidate_paths, cargo_output, linked, node_output, repo, run, run_ok, scan_json,
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

/// Sorted candidate paths of `scan --json <flags...>` over a Cargo app and an npm web project.
fn only(flags: &[&str]) -> Vec<PathBuf> {
    let tmp = tempdir().unwrap();
    cargo_output(&tmp.path().join("app"), 1024);
    node_output(&tmp.path().join("web"), 512);
    let mut paths = candidate_paths(&scan_json(tmp.path(), flags));
    paths.sort();
    paths
}

#[test]
fn only_lists_just_the_named_tool() {
    assert_eq!(only(&["--only", "cargo"]), [Path::new("app/target")]);
}

#[test]
fn only_takes_a_comma_list_or_repeats() {
    let both = [Path::new("app/target"), Path::new("web/node_modules")];
    assert_eq!(only(&["--only", "cargo,node"]), both);
    assert_eq!(only(&["--only", "cargo", "--only", "node"]), both);
}

#[test]
fn reclaim_minimizes_count_then_chooses_the_smallest_sufficient_last_output() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_output(&root.join("huge"), 100);
    node_output(&root.join("medium"), 80);
    cargo_output(&root.join("b"), 24);
    cargo_output(&root.join("a"), 24);
    cargo_output(&root.join("small"), 23);
    cargo_output(&root.join("protected"), 124);
    fs::write(root.join("protected/target/.buildshedkeep"), "").unwrap();

    let rows = scan_json(root, &["--reclaim", "124B"]);
    assert_eq!(
        candidate_paths(&rows),
        [Path::new("huge/target"), Path::new("a/target")]
    );
    let summary = rows.last().unwrap();
    assert_eq!(summary["bytes"], 124);
    assert_eq!(summary["protected"], 1);
    assert_eq!(
        candidate_paths(&scan_json(root, &["--reclaim", "70B"])),
        [Path::new("medium/node_modules")]
    );
    run_ok("clean", root, &["--reclaim", "124B"]);
    assert!(!root.join("huge/target").exists());
    assert!(!root.join("a/target").exists());
    for path in [
        "medium/node_modules",
        "b/target",
        "small/target",
        "protected/target",
    ] {
        assert!(root.join(path).exists(), "{path}");
    }
}

#[test]
fn reclaim_refuses_shortfalls_and_incompatible_requests_before_deletion() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_output(root, 1023);
    node_output(&root.join("other"), 2048);
    let output = run("clean", root, &["--only", "cargo", "--reclaim", "1KiB"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("1023 B eligible"));
    for extra in [
        "--candidate=target",
        "--compress",
        "--large=1MiB",
        "--older-than=7d",
    ] {
        assert!(
            !run("clean", root, &["--reclaim=1B", extra])
                .status
                .success()
        );
    }
    assert!(!run("clean", root, &["--reclaim=0B"]).status.success());
    assert!(root.join("target").exists());
    assert!(root.join("other/node_modules").exists());
}

#[test]
fn reclaim_only_considers_worktrees_when_explicitly_requested() {
    let temp = tempdir().unwrap();
    let owner = temp.path().join("repo");
    let checkout = temp.path().join("linked");
    repo(&owner);
    linked(&owner, &checkout, "topic");
    assert!(!run("clean", &owner, &["--reclaim=1B"]).status.success());
    assert!(checkout.join(".git").exists());
    let rows = scan_json(&owner, &["--reclaim=1B", "--only=worktree"]);
    assert_eq!(rows[0]["type"], "worktree");
}

#[test]
fn clean_candidate_removes_only_exact_selected_paths_and_deduplicates() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_output(root, 14);
    node_output(&root.join("web"), 9);

    let report = run_ok(
        "clean",
        root,
        &["--candidate", "target", "--candidate", "target"],
    );
    let lines: Vec<_> = report.lines().collect();
    assert!(lines[0].starts_with("CANDIDATE") && lines[0].contains("\"target\""));
    assert_eq!(lines[1], "1 candidate, 14 B");
    assert!(!root.join("target").exists());
    assert!(root.join("web/node_modules/lib/index.js").exists());
}

#[test]
fn invalid_selection_preflight_is_all_or_none() {
    for bad in ["missing", "../outside"] {
        let temp = tempdir().unwrap();
        let root = temp.path();
        cargo_output(root, 14);
        let output = run(
            "clean",
            root,
            &["--candidate", "target", "--candidate", bad],
        );
        assert!(!output.status.success(), "accepted {bad}");
        assert!(
            root.join("target/release/app").exists(),
            "partial cleanup for {bad}"
        );
    }

    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_output(root, 14);
    fs::remove_dir_all(root.join("target")).unwrap();
    let output = run("clean", root, &["--candidate", "target"]);
    assert!(!output.status.success());
}

#[test]
fn keep_marker_still_protects_a_selected_candidate() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_output(root, 14);
    fs::write(root.join("target/.buildshedkeep"), "").unwrap();
    let output = run("clean", root, &["--candidate", "target"]);
    assert!(!output.status.success());
    assert!(root.join("target/release/app").exists());
}

#[test]
fn selection_cannot_be_combined_with_compression() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_output(root, 14);
    fs::write(root.join("large.bin"), vec![b'x'; 64]).unwrap();

    let output = run(
        "clean",
        root,
        &["--candidate", "target", "--compress=1", "--large", "0"],
    );
    assert!(!output.status.success());
    assert!(root.join("target/release/app").exists());
    assert!(root.join("large.bin").exists());
}
