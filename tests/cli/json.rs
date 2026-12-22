//! JSONL schema and read-only behavior of `--json`.

use crate::common::{bin, cargo_output, cargo_project, jsonl, node_output, run, run_ok, scan_json};
use std::{fs, path::Path};
use tempfile::tempdir;

#[test]
fn empty_scan_reports_zero_totals() {
    let tmp = tempdir().unwrap();
    let output = run("scan", tmp.path(), &["--json"]);
    assert!(output.status.success());
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        jsonl(&String::from_utf8(output.stdout).unwrap()),
        [
            serde_json::json!({"v": 1, "type": "summary", "candidates": 0, "bytes": 0, "protected": 0})
        ]
    );
    assert_eq!(run_ok("scan", tmp.path(), &[]), "0 candidates, 0 B\n");
}

#[test]
fn candidates_have_version_and_exact_bytes() {
    let tmp = tempdir().unwrap();
    cargo_output(&tmp.path().join("app"), 1024);
    node_output(&tmp.path().join("web"), 512);
    let rows = scan_json(tmp.path(), &[]);
    assert!(rows.iter().all(|row| row["v"] == 1), "{rows:?}");
    assert!(
        rows.iter().all(|row| row["type"] != "directory"),
        "{rows:?}"
    );
    let sized: Vec<(&Path, u64)> = rows
        .iter()
        .filter(|row| row["type"] == "candidate")
        .map(|row| {
            (
                Path::new(row["path"]["text"].as_str().unwrap()),
                row["bytes"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        sized,
        [
            (Path::new("app/target"), 1024),
            (Path::new("web/node_modules"), 512)
        ]
    );
    let summary = rows.last().unwrap();
    assert_eq!(summary["protected"], 0);
    assert_eq!(summary["bytes"], 1536);
}

#[test]
fn reports_candidate_review_and_protected_entries_losslessly_without_mutation() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    cargo_project(root);
    node_output(&root.join("web"), 16);
    fs::write(root.join("web/node_modules/.buildshedkeep"), "").unwrap();
    fs::write(root.join("TestResults.xml"), "<tests/>").unwrap();
    fs::write(root.join("Example.Tests.ps1"), "Describe 'example' {}").unwrap();

    let rows = scan_json(root, &[]);
    let protected_path = Path::new("web").join("node_modules");
    assert!(rows.iter().any(|r| {
        r["v"] == 1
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

#[test]
fn clean_reports_the_preview_then_each_change_and_a_summary() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    cargo_output(root, 1024);
    let preview = scan_json(root, &[]);

    // Without `--yes` it must neither prompt nor delete.
    let refused = bin().args(["clean", "--json"]).arg(root).output().unwrap();
    assert!(!refused.status.success() && refused.stdout.is_empty());
    assert!(root.join("target").exists());

    let rows = jsonl(&run_ok("clean", root, &["--json"]));
    let (before, changes) = rows.split_at(preview.len());
    assert_eq!(before, preview);
    assert_eq!(
        changes,
        [
            serde_json::json!({"v": 1, "type": "deleted", "path": {"text": "target"}, "bytes": 1024}),
            serde_json::json!({"v": 1, "type": "clean_summary", "deleted": 1, "bytes": 1024}),
        ]
    );
    let nothing = jsonl(&run_ok("clean", root, &["--json"]));
    assert_eq!(nothing.last().unwrap()["deleted"], 0);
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
fn failed_scan_emits_no_summary() {
    let tmp = tempdir().unwrap();
    let output = run("scan", &tmp.path().join("missing"), &["--json"]);
    assert!(!output.status.success());
    assert!(
        output.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}
