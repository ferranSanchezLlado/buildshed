//! Black-box regression tests for the CLI v2 surface: flag parsing, staleness,
//! text output, clean confirmation, `--only`, JSON and completions.

use serde_json::Value;
use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

mod common;
use common::{bin, cargo_project, jsonl, write};

/// `purgo <args...>` with `CARGO_TARGET_DIR` cleared.
fn cmd(args: &[&str]) -> Command {
    let mut command = bin();
    command.args(args).env_remove("CARGO_TARGET_DIR");
    command
}

/// `purgo <action> <dir> <flags...>` with `CARGO_TARGET_DIR` cleared.
fn at(action: &str, dir: &Path, flags: &[&str]) -> Command {
    let mut command = bin();
    command
        .arg(action)
        .arg(dir)
        .args(flags)
        .env_remove("CARGO_TARGET_DIR");
    command
}

fn output(command: &mut Command) -> Output {
    command.stdin(Stdio::null()).output().unwrap()
}

/// Runs `command`, asserts success and returns stdout.
fn stdout_ok(command: &mut Command) -> String {
    let out = output(command);
    assert!(
        out.status.success(),
        "{command:?} failed\nstderr: {}\nstdout: {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn succeeds(args: &[&str]) -> bool {
    let dir = tempdir().unwrap();
    let mut full = vec!["scan", dir.path().to_str().unwrap()];
    full.extend(args);
    output(&mut cmd(&full)).status.success()
}

fn scan_rows(dir: &Path, flags: &[&str]) -> Vec<Value> {
    let mut args = vec!["--json"];
    args.extend(flags);
    jsonl(&stdout_ok(&mut at("scan", dir, &args)))
}

fn candidate_paths(rows: &[Value]) -> Vec<&str> {
    rows.iter()
        .filter(|row| row["type"] == "candidate")
        .map(|row| row["path"]["text"].as_str().unwrap())
        .collect()
}

/// A Cargo project in `dir` whose `target/` holds exactly `bytes` bytes of files.
fn cargo_output(dir: &Path, bytes: usize) {
    write(&dir.join("Cargo.toml"), "[package]\nname='fixture'\n");
    write(&dir.join("target/.rustc_info.json"), "{}");
    write(&dir.join("target/release/app"), vec![b'x'; bytes - 2]);
}

/// An npm project in `dir` whose `node_modules/` holds exactly `bytes` bytes of files.
fn node_output(dir: &Path, bytes: usize) {
    write(&dir.join("package.json"), "{}");
    write(&dir.join("package-lock.json"), "{}");
    write(&dir.join("node_modules/.package-lock.json"), "{}");
    write(
        &dir.join("node_modules/lib/index.js"),
        vec![b'x'; bytes - 2],
    );
}

/// Sets the mtime of `path` and everything below it to `days` days ago,
/// children before their parent directory. Unix only: Windows cannot open
/// directories with `File::open`.
#[cfg(unix)]
fn age(path: &Path, days: u64) {
    use std::{
        fs::{self, File, FileTimes},
        time::{Duration, SystemTime},
    };
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            age(&entry.unwrap().path(), days);
        }
    }
    let past = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
    File::open(path)
        .unwrap()
        .set_times(FileTimes::new().set_accessed(past).set_modified(past))
        .unwrap();
}

// 1. DUR / SIZE parsing and removed flags.

#[test]
fn older_than_accepts_zero_hours_days_weeks() {
    for dur in ["0", "12h", "7d", "2w"] {
        assert!(succeeds(&["--older-than", dur]), "--older-than {dur}");
    }
}

#[test]
fn older_than_rejects_bare_number_minutes_and_negative() {
    for dur in ["7", "7m", "-1d"] {
        assert!(!succeeds(&["--older-than", dur]), "--older-than {dur}");
        assert!(
            !succeeds(&[&format!("--older-than={dur}")]),
            "--older-than={dur}"
        );
    }
}

#[test]
fn large_accepts_units_and_zero() {
    for size in ["50MiB", "1GB", "0"] {
        assert!(succeeds(&["--large", size]), "--large {size}");
    }
}

#[test]
fn large_rejects_bare_number_and_unknown_unit() {
    for size in ["50", "50XB"] {
        assert!(!succeeds(&["--large", size]), "--large {size}");
    }
}

#[test]
fn removed_v1_flags_are_rejected() {
    for flags in [
        &["--largest", "5"][..],
        &["--by-directory"],
        &["--large-mib", "1"],
        &["--older-than-days", "1"],
        &["--compress-large"],
    ] {
        assert!(!succeeds(flags), "{flags:?}");
    }
}

// 2. Staleness.

#[test]
fn fresh_output_is_not_a_candidate_by_default() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    let rows = scan_rows(tmp.path(), &[]);
    assert!(candidate_paths(&rows).is_empty(), "{rows:?}");
}

#[test]
fn fresh_output_is_listed_as_recently_modified_with_verbose() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    let out = stdout_ok(&mut at("scan", tmp.path(), &["-v"]));
    assert_eq!(
        out,
        "PROTECTED  \"target\"  [modified within --older-than]\n0 candidates, 0 B\n"
    );
}

#[test]
fn fresh_output_is_protected_as_recently_modified_in_json() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    let rows = scan_rows(tmp.path(), &[]);
    assert!(
        rows.iter().any(|row| row["type"] == "protected"
            && row["path"]["text"] == "target"
            && row["reason"] == "recently_modified"),
        "{rows:?}"
    );
}

#[test]
fn fresh_output_is_a_candidate_with_older_than_zero() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    let rows = scan_rows(tmp.path(), &["--older-than", "0"]);
    assert_eq!(candidate_paths(&rows), ["target"]);
}

#[cfg(unix)]
#[test]
fn output_untouched_for_30_days_is_a_candidate_by_default() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    age(&tmp.path().join("target"), 30);
    let rows = scan_rows(tmp.path(), &[]);
    assert_eq!(candidate_paths(&rows), ["target"]);
}

// 3. Human sizes and sort order.

#[test]
fn candidates_print_largest_first_with_iec_sizes() {
    let tmp = tempdir().unwrap();
    node_output(&tmp.path().join("a-web"), 512);
    cargo_output(&tmp.path().join("z-app"), 1024);
    let out = stdout_ok(&mut at("scan", tmp.path(), &["--older-than", "0"]));
    assert_eq!(
        out,
        "CANDIDATE   1.0 KiB  \"z-app/target\"  [cargo build [--release]]\n\
         CANDIDATE     512 B  \"a-web/node_modules\"  [npm ci]\n\
         2 candidates, 1.5 KiB\n"
    );
}

// 4. Summary lines.

#[test]
fn single_candidate_uses_singular_noun() {
    let tmp = tempdir().unwrap();
    cargo_output(tmp.path(), 1024);
    let out = stdout_ok(&mut at("scan", tmp.path(), &["--older-than", "0"]));
    assert_eq!(
        out,
        "CANDIDATE   1.0 KiB  \"target\"  [cargo build [--release]]\n1 candidate, 1.0 KiB\n"
    );
}

#[test]
fn protected_count_is_summarised_without_verbose() {
    let tmp = tempdir().unwrap();
    cargo_output(&tmp.path().join("app"), 1024);
    node_output(&tmp.path().join("web"), 512);
    let out = stdout_ok(&mut at("scan", tmp.path(), &[]));
    assert_eq!(out, "0 candidates, 0 B\n2 protected (use -v to list)\n");
}

#[test]
fn protected_lines_appear_only_with_verbose() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    let quiet = stdout_ok(&mut at("scan", tmp.path(), &[]));
    let verbose = stdout_ok(&mut at("scan", tmp.path(), &["--verbose"]));
    assert!(!quiet.contains("PROTECTED"), "{quiet}");
    assert!(verbose.starts_with("PROTECTED  \"target\""), "{verbose}");
    assert!(!verbose.contains("use -v to list"), "{verbose}");
}

// 5. Clean confirmation.

#[test]
fn clean_without_yes_refuses_when_stdin_is_not_a_terminal() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    let mut child = at("clean", tmp.path(), &["--older-than", "0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The process may exit before reading; a broken pipe is fine.
    let _ = child.stdin.take().unwrap().write_all(b"y\n");
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("refusing to delete without confirmation; rerun with --yes"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(tmp.path().join("target/release/app").is_file());
}

#[test]
fn clean_with_yes_deletes_and_reports_total() {
    let tmp = tempdir().unwrap();
    cargo_output(tmp.path(), 1024);
    let out = stdout_ok(&mut at(
        "clean",
        tmp.path(),
        &["--yes", "--older-than", "0"],
    ));
    assert!(!tmp.path().join("target").exists());
    assert!(
        out.lines().any(|l| l == "DELETED     1.0 KiB  \"target\""),
        "{out}"
    );
    assert_eq!(out.lines().last(), Some("Deleted 1 output (1.0 KiB)."));
}

#[test]
fn clean_with_nothing_to_do_says_so_and_succeeds() {
    let tmp = tempdir().unwrap();
    let out = stdout_ok(&mut at("clean", tmp.path(), &[]));
    assert_eq!(out.lines().last(), Some("Nothing to clean."));
}

// 6. `--only`.

fn cargo_and_node(root: &Path) {
    cargo_output(&root.join("app"), 1024);
    node_output(&root.join("web"), 512);
}

fn only(root: &Path, flags: &[&str]) -> Vec<String> {
    let mut args = vec!["--older-than", "0"];
    args.extend(flags);
    let rows = scan_rows(root, &args);
    let mut paths: Vec<String> = candidate_paths(&rows)
        .into_iter()
        .map(str::to_owned)
        .collect();
    paths.sort();
    paths
}

#[test]
fn only_cargo_lists_only_cargo_output() {
    let tmp = tempdir().unwrap();
    cargo_and_node(tmp.path());
    assert_eq!(only(tmp.path(), &["--only", "cargo"]), ["app/target"]);
}

#[test]
fn only_node_lists_only_node_output() {
    let tmp = tempdir().unwrap();
    cargo_and_node(tmp.path());
    assert_eq!(only(tmp.path(), &["--only", "node"]), ["web/node_modules"]);
}

#[test]
fn only_comma_list_selects_both_tools() {
    let tmp = tempdir().unwrap();
    cargo_and_node(tmp.path());
    assert_eq!(
        only(tmp.path(), &["--only", "cargo,node"]),
        ["app/target", "web/node_modules"]
    );
}

#[test]
fn only_is_repeatable() {
    let tmp = tempdir().unwrap();
    cargo_and_node(tmp.path());
    assert_eq!(
        only(tmp.path(), &["--only", "cargo", "--only", "node"]),
        ["app/target", "web/node_modules"]
    );
}

#[test]
fn only_rejects_unknown_tool() {
    assert!(!succeeds(&["--only", "no-such-tool"]));
}

// 7. JSON.

#[test]
fn json_reports_protected_records_and_count_without_verbose() {
    let tmp = tempdir().unwrap();
    cargo_and_node(tmp.path());
    let rows = scan_rows(tmp.path(), &[]);
    assert!(rows.iter().all(|row| row["v"] == 1), "{rows:?}");
    assert!(
        rows.iter().all(|row| row["type"] != "directory"),
        "{rows:?}"
    );
    let protected = rows.iter().filter(|row| row["type"] == "protected").count();
    assert_eq!(protected, 2, "{rows:?}");
    let summary = rows.last().unwrap();
    assert_eq!(summary["type"], "summary");
    assert_eq!(summary["protected"], 2);
    assert_eq!(summary["candidates"], 0);
}

#[test]
fn json_candidates_have_version_and_exact_bytes() {
    let tmp = tempdir().unwrap();
    cargo_and_node(tmp.path());
    let rows = scan_rows(tmp.path(), &["--older-than", "0"]);
    assert!(rows.iter().all(|row| row["v"] == 1), "{rows:?}");
    assert!(
        rows.iter().all(|row| row["type"] != "directory"),
        "{rows:?}"
    );
    let sized: Vec<(&str, u64)> = rows
        .iter()
        .filter(|row| row["type"] == "candidate")
        .map(|row| {
            (
                row["path"]["text"].as_str().unwrap(),
                row["bytes"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(sized, [("app/target", 1024), ("web/node_modules", 512)]);
    let summary = rows.last().unwrap();
    assert_eq!(summary["protected"], 0);
    assert_eq!(summary["bytes"], 1536);
}

// 8. Completions.

#[test]
fn completions_print_scripts_for_zsh_and_bash() {
    for shell in ["zsh", "bash"] {
        let out = stdout_ok(&mut cmd(&["completions", shell]));
        assert!(!out.trim().is_empty(), "completions {shell}");
    }
}

#[test]
fn active_and_unselected_outputs_are_not_reviewed_inside() {
    let tmp = tempdir().unwrap();
    cargo_output(tmp.path(), 4096);
    for flags in [
        &["--large", "1KiB"][..],
        &["--large", "1KiB", "--only", "node", "--older-than", "0"],
    ] {
        let out = stdout_ok(&mut at("scan", tmp.path(), flags));
        assert!(!out.contains("REVIEW"), "{flags:?}:\n{out}");
    }
}
