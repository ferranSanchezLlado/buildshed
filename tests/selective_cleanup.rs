//! CLI coverage for preview order and explicitly selected cleanup.

use std::{fs, path::Path};
use tempfile::tempdir;

mod common;
use common::{git, linked, repo, run, run_ok, scan_json, write};

fn cargo_candidate(root: &Path, path: &str, payload_size: usize) {
    let target = root.join(path);
    write(&target.join(".rustc_info.json"), "{}");
    write(&target.join("release/app"), vec![b'x'; payload_size]);
    fs::write(root.join("Cargo.toml"), "[package]").unwrap();
}

fn node_candidate(root: &Path, payload_size: usize) {
    write(&root.join("web/package.json"), "{}");
    write(&root.join("web/package-lock.json"), "{}");
    write(&root.join("web/node_modules/pkg"), vec![b'x'; payload_size]);
    write(&root.join("web/node_modules/.package-lock.json"), "{}");
}

#[test]
fn preview_sorts_sized_records_by_bytes_then_path() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    for project in ["b", "a"] {
        cargo_candidate(&root.join(project), "target", 10);
    }
    node_candidate(root, 2000);
    fs::write(root.join("review.bin"), vec![b'x'; 500]).unwrap();

    let rows = scan_json(root, &["--large", "500B"]);
    let sized: Vec<_> = rows
        .iter()
        .filter(|row| row["bytes"].is_number() && row["type"] != "summary")
        .map(|row| {
            (
                row["type"].as_str().unwrap(),
                row["path"]["text"].as_str().unwrap(),
            )
        })
        .collect();
    let a = Path::new("a").join("target");
    let b = Path::new("b").join("target");
    let web = Path::new("web").join("node_modules");
    assert_eq!(
        sized,
        [
            ("candidate", web.to_str().unwrap()),
            ("review", "review.bin"),
            ("candidate", a.to_str().unwrap()),
            ("candidate", b.to_str().unwrap()),
        ]
    );
    let summary = rows.last().unwrap();
    assert_eq!(summary["candidates"], 3);
    assert_eq!(summary["protected"], 0);

    let text = run_ok("scan", root, &["--large", "500B"]);
    let labels: Vec<_> = text
        .lines()
        .map(|line| line.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(
        labels,
        ["CANDIDATE", "REVIEW", "CANDIDATE", "CANDIDATE", "3"],
        "{text}"
    );
    assert!(
        text.lines()
            .nth(1)
            .unwrap()
            .starts_with("REVIEW        500 B  ")
    );
    assert!(text.lines().nth(2).unwrap().contains(&format!("{a:?}")));
}

#[test]
fn removed_preview_modes_are_rejected() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    for args in [
        &["--largest", "1"][..],
        &["--by-directory"],
        &["--large-mib", "1"],
        &["--older-than-days", "1"],
        &["--compress-large=3"],
    ] {
        let output = run("scan", root, args);
        assert!(!output.status.success(), "accepted {args:?}");
    }
}

#[test]
fn clean_candidate_removes_only_exact_selected_paths_and_deduplicates() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_candidate(root, "target", 12);
    node_candidate(root, 7);

    let report = run_ok(
        "clean",
        root,
        &["--candidate", "target", "--candidate", "target"],
    );
    let lines: Vec<_> = report.lines().collect();
    assert!(lines[0].starts_with("CANDIDATE") && lines[0].contains("\"target\""));
    assert_eq!(lines[1], "1 candidate, 14 B");
    assert!(!root.join("target").exists());
    assert!(root.join("web/node_modules/pkg").exists());
}

#[test]
fn invalid_selection_preflight_is_all_or_none() {
    for bad in ["missing", "../outside"] {
        let temp = tempdir().unwrap();
        let root = temp.path();
        cargo_candidate(root, "target", 12);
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
    cargo_candidate(root, "target", 12);
    fs::remove_dir_all(root.join("target")).unwrap();
    let output = run("clean", root, &["--candidate", "target"]);
    assert!(!output.status.success());
}

#[test]
fn explicitly_selected_external_worktree_is_removed_without_deleting_branch() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main");
    let outside = temp.path().join("outside");
    repo(&main);
    linked(&main, &outside, "external-topic");

    let reported = outside.canonicalize().unwrap();
    let rows = scan_json(&main, &[]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["type"], "worktree");
    assert_eq!(rows[0]["path"]["text"].as_str(), reported.to_str());
    assert_eq!(rows[0]["bytes"], rows[1]["bytes"]);
    assert!(outside.exists());

    run_ok("clean", &main, &["--candidate", reported.to_str().unwrap()]);
    assert!(!outside.exists());
    assert!(git(&main, &["branch", "--list", "external-topic"]).contains("external-topic"));
}

#[test]
fn exclusions_and_keep_markers_remain_protected_from_selection() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_candidate(root, "target", 12);
    fs::write(root.join("target/.purgokeep"), "").unwrap();
    let output = run("clean", root, &["--candidate", "target"]);
    assert!(!output.status.success());
    assert!(root.join("target/release/app").exists());
}

#[test]
fn empty_scan_has_zero_totals() {
    let empty = tempdir().unwrap();
    let rows = scan_json(empty.path(), &[]);
    assert_eq!(
        rows,
        [
            serde_json::json!({"v": 2, "type": "summary", "candidates": 0, "bytes": 0, "protected": 0})
        ]
    );
    assert_eq!(run_ok("scan", empty.path(), &[]), "0 candidates, 0 B\n");
}

#[test]
fn selection_cannot_be_combined_with_compression() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_candidate(root, "target", 12);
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
