//! CLI coverage for ranked and grouped scan previews and explicitly selected cleanup.

use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(action: &str, root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg(action)
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

fn rows(output: &std::process::Output) -> Vec<Value> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn cargo_candidate(root: &Path, path: &str, payload_size: usize) {
    let target = root.join(path);
    fs::create_dir_all(target.join("release")).unwrap();
    fs::write(target.join(".rustc_info.json"), "{}").unwrap();
    fs::write(target.join("release/app"), vec![b'x'; payload_size]).unwrap();
    fs::write(root.join("Cargo.toml"), "[package]").unwrap();
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

#[test]
fn largest_limits_sorted_candidate_rows_and_reports_subset_totals() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_candidate(root, "target", 40);
    fs::create_dir_all(root.join("web/node_modules")).unwrap();
    fs::write(root.join("web/package.json"), "{}").unwrap();
    fs::write(root.join("web/package-lock.json"), "{}").unwrap();
    fs::write(root.join("web/node_modules/pkg"), vec![b'x'; 200]).unwrap();
    fs::write(root.join("web/node_modules/.package-lock.json"), "{}").unwrap();

    let all = rows(&run("scan", root, &["--json"]));
    let candidates: Vec<_> = all.iter().filter(|r| r["type"] == "candidate").collect();
    assert_eq!(candidates.len(), 2);
    let mut expected = candidates.clone();
    expected.sort_by(|a, b| {
        b["bytes"]
            .as_u64()
            .cmp(&a["bytes"].as_u64())
            .then_with(|| a["path"]["text"].as_str().cmp(&b["path"]["text"].as_str()))
    });

    let limited = rows(&run("scan", root, &["--json", "--largest", "1"]));
    let shown: Vec<_> = limited
        .iter()
        .filter(|r| r["type"] == "candidate")
        .collect();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["path"], expected[0]["path"]);
    assert_eq!(shown[0]["bytes"], expected[0]["bytes"]);
    let summary = limited.last().unwrap();
    assert_eq!(summary["type"], "summary");
    assert_eq!(summary["candidates"], 1);
    assert_eq!(summary["bytes"], shown[0]["bytes"]);
    assert_eq!(summary["omitted"], 1);
    assert_eq!(
        summary["omitted_bytes"].as_u64().unwrap(),
        expected[1]["bytes"].as_u64().unwrap()
    );

    let zero = run("scan", root, &["--json", "--largest", "0"]);
    assert!(!zero.status.success());
}

#[test]
fn directory_preview_totals_removals_by_first_containing_directory() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_candidate(root, "target", 40);
    let ninja_log = b"# ninja log v7\n";
    fs::write(root.join(".ninja_log"), ninja_log).unwrap();
    fs::write(root.join("build.ninja"), "").unwrap();
    for (project, bytes) in [("b", 10), ("a", 10), ("group/one", 200), ("group/two", 100)] {
        cargo_candidate(&root.join(project), "target", bytes);
    }
    cargo_candidate(&root.join("kept"), "target", 400);
    fs::write(root.join("kept/target/.purgokeep"), "").unwrap();
    fs::write(root.join("review.bin"), vec![b'x'; 800]).unwrap();

    let full = rows(&run("scan", root, &["--json", "--large-mib", "0"]));
    assert!(full.iter().any(|row| row["type"] == "protected"));
    assert!(full.iter().any(|row| row["type"] == "review"));

    let grouped = rows(&run(
        "scan",
        root,
        &["--by-directory", "--json", "--large-mib", "0"],
    ));
    let expected: Vec<_> = [
        ("group", 2, 304),
        (".", 2, 42 + ninja_log.len()),
        ("a", 1, 12),
        ("b", 1, 12),
    ]
    .into_iter()
    .map(|(bucket, candidates, bytes)| {
        json!({"v": 1, "type": "directory", "bucket": {"text": bucket}, "candidates": candidates, "bytes": bytes})
    })
    .collect();
    assert_eq!(&grouped[..grouped.len() - 1], expected);
    assert_eq!(grouped.last(), full.last());

    let bare = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .current_dir(root)
        .arg("--by-directory")
        .output()
        .unwrap();
    assert!(bare.status.success(), "{bare:?}");
    let stdout = String::from_utf8(bare.stdout).unwrap();
    assert!(stdout.lines().next().unwrap().starts_with("DIRECTORY"));
    assert!(stdout.contains(r#""group"  [2 candidates]"#));
    assert!(stdout.ends_with("6 candidates, 385 logical bytes\n"));
    assert!(root.join("target/release/app").exists());
    assert!(root.join("group/two/target/release/app").exists());

    let selected = run("clean", root, &["--candidate", "group"]);
    assert!(!selected.status.success());
    assert!(root.join("group/two/target/release/app").exists());
}

#[test]
fn directory_preview_handles_empty_scans_and_conflicting_modes() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let empty = rows(&run("scan", root, &["--by-directory", "--json"]));
    assert_eq!(
        empty,
        [json!({"v": 1, "type": "summary", "candidates": 0, "bytes": 0})]
    );
    for (action, args) in [
        ("clean", vec!["--by-directory"]),
        ("scan", vec!["--by-directory", "--largest", "1"]),
        ("scan", vec!["--by-directory", "--compress-large=0"]),
    ] {
        let output = run(action, root, &args);
        assert!(!output.status.success(), "accepted {action} {args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("--by-directory"));
    }
    let help = run("scan", root, &["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--by-directory"));
}

#[test]
fn clean_candidate_removes_only_exact_selected_paths_and_deduplicates() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_candidate(root, "target", 12);
    fs::create_dir_all(root.join("web/node_modules")).unwrap();
    fs::write(root.join("web/package.json"), "{}").unwrap();
    fs::write(root.join("web/package-lock.json"), "{}").unwrap();
    fs::write(root.join("web/node_modules/pkg"), "package").unwrap();
    fs::write(root.join("web/node_modules/.package-lock.json"), "{}").unwrap();

    let output = run(
        "clean",
        root,
        &[
            "--candidate",
            "target",
            "--candidate",
            "target",
            "--older-than-days",
            "0",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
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
    fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-b", "main"]);
    git(&main, &["config", "user.email", "test@example.com"]);
    git(&main, &["config", "user.name", "Test"]);
    fs::write(main.join("tracked"), "base").unwrap();
    git(&main, &["add", "tracked"]);
    git(&main, &["commit", "-m", "initial"]);
    git(
        &main,
        &[
            "worktree",
            "add",
            "-b",
            "external-topic",
            outside.to_str().unwrap(),
        ],
    );

    let reported = outside.canonicalize().unwrap();
    let grouped = rows(&run(
        "scan",
        &main,
        &["--by-directory", "--json", "--older-than-days", "0"],
    ));
    assert_eq!(grouped.len(), 2);
    assert_eq!(grouped[0]["type"], "directory");
    assert_eq!(grouped[0]["bucket"]["text"].as_str(), reported.to_str());
    assert_eq!(grouped[0]["candidates"], 1);
    assert_eq!(grouped[0]["bytes"], grouped[1]["bytes"]);
    assert!(outside.exists());

    let output = run(
        "clean",
        &main,
        &[
            "--candidate",
            reported.to_str().unwrap(),
            "--older-than-days",
            "0",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!outside.exists());
    let branch = Command::new("git")
        .current_dir(&main)
        .args(["branch", "--list", "external-topic"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&branch.stdout).contains("external-topic"));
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
fn largest_ties_use_reported_path_order_and_empty_scan_has_zero_totals() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    for project in ["b", "a"] {
        let project_root = root.join(project);
        cargo_candidate(&project_root, "target", 10);
    }

    let all = rows(&run("scan", root, &["--json"]));
    let candidates: Vec<_> = all.iter().filter(|r| r["type"] == "candidate").collect();
    assert_eq!(candidates.len(), 2);
    assert_eq!(candidates[0]["bytes"], candidates[1]["bytes"]);
    let first_path = Path::new("a").join("target");
    assert_eq!(candidates[0]["path"]["text"].as_str(), first_path.to_str());
    assert_eq!(
        candidates[1]["path"]["text"].as_str(),
        Path::new("b").join("target").to_str()
    );

    let first = rows(&run("scan", root, &["--json", "--largest", "1"]));
    let selected = first.iter().find(|r| r["type"] == "candidate").unwrap();
    assert_eq!(selected["path"]["text"].as_str(), first_path.to_str());

    let empty = tempdir().unwrap();
    let empty_rows = rows(&run("scan", empty.path(), &["--json", "--largest", "1"]));
    assert_eq!(empty_rows.len(), 1);
    assert_eq!(empty_rows[0]["type"], "summary");
    assert_eq!(empty_rows[0]["candidates"], 0);
    assert_eq!(empty_rows[0]["bytes"], 0);
}

#[test]
fn selection_options_cannot_be_combined_with_compression() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_candidate(root, "target", 12);
    fs::write(root.join("large.bin"), vec![b'x'; 64]).unwrap();

    for args in [
        vec![
            "--candidate",
            "target",
            "--compress-large=1",
            "--large-mib",
            "0",
        ],
        vec!["--largest", "1", "--compress-large=1", "--large-mib", "0"],
    ] {
        let output = run("clean", root, &args);
        assert!(!output.status.success());
        assert!(root.join("target/release/app").exists());
        assert!(root.join("large.bin").exists());
    }
}
