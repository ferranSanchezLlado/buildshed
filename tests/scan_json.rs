//! JSONL schema and read-only behavior for `scan --json`.

use std::{fs, path::Path};
use tempfile::tempdir;

mod common;
use common::{cargo_project, jsonl, linked, repo, run, scan_json, write};

#[test]
fn empty_scan_emits_versioned_summary_only() {
    let tmp = tempdir().unwrap();
    let output = run("scan", tmp.path(), &["--json"]);
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success());
    let rows = jsonl(&String::from_utf8(output.stdout).unwrap());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["v"], 1);
    assert_eq!(rows[0]["type"], "summary");
    assert_eq!(rows[0]["candidates"], 0);
    assert_eq!(rows[0]["bytes"], 0);
}

#[test]
fn reports_candidate_review_and_protected_entries_losslessly_without_mutation() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    cargo_project(root);
    for name in [
        "web/package.json",
        "web/package-lock.json",
        "web/node_modules/.package-lock.json",
    ] {
        write(&root.join(name), "{}");
    }
    fs::write(root.join("web/node_modules/.purgokeep"), "").unwrap();
    fs::write(root.join("TestResults.xml"), "<tests/>").unwrap();
    fs::write(root.join("Example.Tests.ps1"), "Describe 'example' {}").unwrap();

    let rows = scan_json(root, &[]);
    let protected_path = Path::new("web").join("node_modules");
    assert!(rows.iter().any(|r| {
        r["v"] == 2
            && r["type"] == "candidate"
            && r["path"]["text"] == "target"
            && r["bytes"].is_number()
            && r["hint"].is_string()
    }));
    assert!(rows.iter().any(|r| {
        r["type"] == "protected"
            && r["path"]["text"] == protected_path.to_str().unwrap()
            && r["reason"] == "keep_marker"
    }));
    assert!(rows.iter().any(|r| {
        r["type"] == "review" && r["path"]["text"] == "TestResults.xml" && r["bytes"].is_number()
    }));
    // Protected records come first whatever the verbosity, then sized ones, then totals.
    assert_eq!(rows[0]["type"], "protected");
    assert!(rows[1..].iter().all(|r| r["type"] != "protected"));
    let summary = rows.last().unwrap();
    assert_eq!(summary["type"], "summary");
    assert_eq!(summary["candidates"], 1);
    assert_eq!(summary["protected"], 1);
    assert!(summary.get("omitted").is_none() && summary.get("compression_candidates").is_none());
    assert_eq!(scan_json(root, &["-v"]), rows);
    assert!(root.join("target/release/app").is_file());
}

#[cfg(unix)]
#[test]
fn newline_filename_is_preserved_in_json_string() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("line\nname"), vec![b'x'; 8]).unwrap();
    let rows = scan_json(root, &["--large", "0"]);
    assert!(
        rows.iter()
            .any(|r| { r["type"] == "review" && r["path"]["text"] == "line\nname" })
    );
    assert_eq!(rows.last().unwrap()["type"], "summary");
}

#[cfg(target_os = "linux")]
#[test]
fn invalid_utf8_filename_uses_unix_byte_path() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let name = OsStr::from_bytes(b"bad-\xff-name");
    fs::write(root.join(name), vec![b'x'; 8]).unwrap();
    let rows = scan_json(root, &["--large", "0"]);
    assert!(rows.iter().any(|r| {
        r["type"] == "review" && r["path"]["unix_bytes"] == serde_json::json!(b"bad-\xff-name")
    }));
    assert_eq!(rows.last().unwrap()["type"], "summary");
}

#[test]
fn clean_json_is_rejected_and_failed_scan_has_no_summary() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("project");
    cargo_project(&root);
    let output = run("clean", &root, &["--json"]);
    assert!(!output.status.success());
    assert!(root.join("target/release/app").exists());

    let output = run("scan", &tmp.path().join("missing"), &["--json"]);
    assert!(!output.status.success());
    assert!(
        output.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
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
fn worktree_records_include_path_and_branch() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("archive");
    let main = root.join("main");
    let linked_path = root.join("linked");
    repo(&main);
    linked(&main, &linked_path, "json-topic");

    let rows = scan_json(&root, &["--older-than", "0"]);
    assert!(rows.iter().any(|r| {
        r["v"] == 2
            && r["type"] == "worktree"
            && r["path"]["text"] == "linked"
            && r["branch"] == "json-topic"
            && r["bytes"].is_number()
    }));
    assert_eq!(rows.last().unwrap()["type"], "summary");
    assert!(linked_path.join("tracked").is_file());

    let rows = scan_json(&main, &["--older-than", "0"]);
    let external = linked_path.canonicalize().unwrap();
    assert!(rows.iter().any(|r| r["type"] == "worktree"
        && r["branch"] == "json-topic"
        && r["path"]["text"].as_str().map(Path::new) == Some(external.as_path())));
    assert_eq!(rows.last().unwrap()["candidates"], 1);
}
