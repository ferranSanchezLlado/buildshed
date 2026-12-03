//! JSONL schema and read-only behavior for `scan --json`.

use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn jsonl(stdout: &str) -> Vec<Value> {
    stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{line}: {e}")))
        .collect()
}

fn scan(root: &Path, flags: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg("scan")
        .arg(root)
        .arg("--json")
        .args(flags)
        .output()
        .unwrap()
}

fn successful_rows(output: &std::process::Output) -> Vec<Value> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    jsonl(&String::from_utf8(output.stdout.clone()).unwrap())
}

#[test]
fn empty_scan_emits_versioned_summary_only() {
    let tmp = tempdir().unwrap();
    let output = scan(tmp.path(), &[]);
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rows = successful_rows(&output);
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
    fs::create_dir_all(root.join("target/release")).unwrap();
    fs::write(root.join("Cargo.toml"), "[package]").unwrap();
    fs::write(root.join("target/.rustc_info.json"), "{}").unwrap();
    fs::write(root.join("target/release/app"), "compiled").unwrap();
    fs::create_dir_all(root.join("web/node_modules")).unwrap();
    fs::write(root.join("web/package.json"), "{}").unwrap();
    fs::write(root.join("web/package-lock.json"), "{}").unwrap();
    fs::write(root.join("web/node_modules/.package-lock.json"), "{}").unwrap();
    fs::write(root.join("web/node_modules/.purgokeep"), "").unwrap();
    fs::write(root.join("TestResults.xml"), "<tests/>").unwrap();
    fs::write(root.join("Example.Tests.ps1"), "Describe 'example' {}").unwrap();

    let output = scan(root, &[]);
    let rows = successful_rows(&output);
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
    assert_eq!(rows.last().unwrap()["type"], "summary");
    assert_eq!(rows.last().unwrap()["candidates"], 1);
    assert!(root.join("target/release/app").is_file());
}

#[cfg(unix)]
#[test]
fn newline_filename_is_preserved_in_json_string() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("line\nname"), vec![b'x'; 8]).unwrap();
    let output = scan(root, &["--large-mib", "0"]);
    let rows = successful_rows(&output);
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
    let output = scan(root, &["--large-mib", "0"]);
    let rows = successful_rows(&output);
    assert!(rows.iter().any(|r| {
        r["type"] == "review" && r["path"]["unix_bytes"] == serde_json::json!(b"bad-\xff-name")
    }));
    assert_eq!(rows.last().unwrap()["type"], "summary");
}

#[test]
fn clean_json_is_rejected_and_failed_scan_has_no_summary() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("project");
    fs::create_dir_all(root.join("target/release")).unwrap();
    fs::write(root.join("Cargo.toml"), "[package]").unwrap();
    fs::write(root.join("target/.rustc_info.json"), "{}").unwrap();
    fs::write(root.join("target/release/app"), "keep").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg("clean")
        .arg(&root)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(root.join("target/release/app").exists());

    let output = scan(&tmp.path().join("missing"), &[]);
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
    fs::create_dir_all(project.join("target")).unwrap();
    fs::write(project.join("Cargo.toml"), "").unwrap();
    fs::write(project.join("target/.rustc_info.json"), "{}").unwrap();
    fs::write(project.join(".git"), "invalid pointer").unwrap();
    let output = scan(tmp.path(), &[]);
    let rows = successful_rows(&output);
    assert_eq!(rows[0]["type"], "review");
    assert_eq!(rows.last().unwrap()["type"], "summary");
    assert_eq!(rows.last().unwrap()["candidates"], 0);
    assert!(project.join("target/.rustc_info.json").is_file());
}

#[test]
fn worktree_records_include_path_and_branch() {
    fn git(cwd: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(cwd)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    let tmp = tempdir().unwrap();
    let root = tmp.path().join("archive");
    let main = root.join("main");
    let linked = root.join("linked");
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
            "json-topic",
            linked.to_str().unwrap(),
        ],
    );

    let output = scan(&root, &["--older-than-days", "0"]);
    let rows = successful_rows(&output);
    assert!(rows.iter().any(|r| {
        r["v"] == 1
            && r["type"] == "worktree"
            && r["path"]["text"] == "linked"
            && r["branch"] == "json-topic"
            && r["bytes"].is_number()
    }));
    assert_eq!(rows.last().unwrap()["type"], "summary");
    assert!(linked.join("tracked").is_file());

    let rows = successful_rows(&scan(&main, &["--older-than-days", "0"]));
    let external = linked.canonicalize().unwrap();
    assert!(rows.iter().any(|r| r["type"] == "worktree"
        && r["branch"] == "json-topic"
        && r["path"]["text"].as_str().map(Path::new) == Some(external.as_path())));
    assert_eq!(rows.last().unwrap()["candidates"], 1);
}
