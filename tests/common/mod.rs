//! Helpers shared by the integration test binaries; each binary uses a subset.
#![allow(dead_code)]

use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::SystemTime,
};

/// The buildshed binary under test, with no arguments.
pub fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_buildshed"))
}

/// Includes outputs and checkouts regardless of their last activity.
pub const ANY_AGE: &[&str] = &["--older-than", "0"];

/// The default cutoff, spelled out because [`buildshed`] otherwise disables it.
pub const DEFAULT_AGE: &[&str] = &["--older-than=7d"];

/// `buildshed <action> <path> <flags...>`, ready for extra `env`/`current_dir` setup.
/// The action `scan` is the bare preview, `buildshed <path> <flags...>`.
///
/// Fixtures are freshly created, so this passes `--older-than=0` unless `flags`
/// set their own age. `clean` also gets `--yes`: tests never have a terminal.
pub fn buildshed(action: &str, path: &Path, flags: &[&str]) -> Command {
    let mut command = bin();
    if action != "scan" {
        command.arg(action);
    }
    command.arg(path).args(flags);
    if matches!(action, "scan" | "clean")
        && !flags.iter().any(|flag| flag.starts_with("--older-than"))
    {
        command.arg("--older-than=0");
    }
    if action == "clean" {
        command.arg("--yes");
    }
    command
}

/// Runs `buildshed <action> <path> <flags...>` without checking the exit status.
pub fn run(action: &str, path: &Path, flags: &[&str]) -> Output {
    buildshed(action, path, flags).output().unwrap()
}

/// Whether `buildshed <empty dir> <flags...>` accepts `flags`.
pub fn scan_accepts(flags: &[&str]) -> bool {
    let dir = tempfile::tempdir().unwrap();
    run("scan", dir.path(), flags).status.success()
}

/// Runs `command`, asserts that it succeeded and returns its stdout.
pub fn ok(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?} failed\nstderr: {}\nstdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Runs `buildshed <action> <path> <flags...>`, asserts success and returns stdout.
pub fn run_ok(action: &str, path: &Path, flags: &[&str]) -> String {
    ok(&mut buildshed(action, path, flags))
}

/// Runs a successful `buildshed clean <path>` and returns its report.
pub fn clean(path: &Path) -> String {
    run_ok("clean", path, &[])
}

/// Parses `--json` output, one JSON value per line.
pub fn jsonl(stdout: &str) -> Vec<Value> {
    stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{line}: {e}")))
        .collect()
}

/// Rows of a successful `buildshed <path> --json <flags...>`.
pub fn scan_json(path: &Path, flags: &[&str]) -> Vec<Value> {
    let mut args = vec!["--json"];
    args.extend(flags);
    jsonl(&run_ok("scan", path, &args))
}

/// Reported paths of the candidate rows among `rows`, in report order.
pub fn candidate_paths(rows: &[Value]) -> Vec<PathBuf> {
    rows.iter()
        .filter(|row| row["type"] == "candidate")
        .map(|row| PathBuf::from(row["path"]["text"].as_str().unwrap()))
        .collect()
}

/// Reported paths of every candidate row in the JSON preview.
pub fn candidates(path: &Path) -> Vec<PathBuf> {
    candidate_paths(&scan_json(path, &[]))
}

/// Writes `contents` to `path`, creating parent directories first.
pub fn write(path: &Path, contents: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// A Cargo project at `root` with a recognizable `target/` holding `release/app`.
pub fn cargo_project(root: &Path) {
    cargo_output(root, 1024);
}

/// A Cargo project at `root` whose `target/` holds exactly `bytes` bytes of files.
pub fn cargo_output(root: &Path, bytes: usize) {
    write(&root.join("Cargo.toml"), "[package]\nname='fixture'\n");
    write(&root.join("target/.rustc_info.json"), "{}");
    write(&root.join("target/release/app"), vec![b'x'; bytes - 2]);
}

/// An npm project at `root` whose `node_modules/` holds exactly `bytes` bytes of files.
pub fn node_output(root: &Path, bytes: usize) {
    write(&root.join("package.json"), "{}");
    write(&root.join("package-lock.json"), "{}");
    write(&root.join("node_modules/.package-lock.json"), "{}");
    write(
        &root.join("node_modules/lib/index.js"),
        vec![b'x'; bytes - 2],
    );
}

/// Sets the mtime of the file at `path`.
pub fn set_modified(path: &Path, time: SystemTime) {
    let file = fs::File::options().append(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

/// Sets the mtime of `path` and everything below it to `days` days ago,
/// children before their parent directory. Unix only: Windows cannot open
/// directories with `File::open`.
#[cfg(unix)]
pub fn age(path: &Path, days: u64) {
    use std::{
        fs::{File, FileTimes},
        time::Duration,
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

/// Runs `git <args>` in `cwd`, asserts success and returns stdout.
pub fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// A repository on `main` with one commit containing `tracked` ("base").
pub fn repo(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-b", "main"]);
    git(path, &["config", "user.email", "test@example.com"]);
    git(path, &["config", "user.name", "Test"]);
    fs::write(path.join("tracked"), "base").unwrap();
    git(path, &["add", "tracked"]);
    git(path, &["commit", "-m", "initial"]);
}

/// Adds a linked worktree at `path` on a new `branch` of `owner`.
pub fn linked(owner: &Path, path: &Path, branch: &str) {
    // Git for Windows refuses verbatim paths.
    let path = path.to_str().unwrap().trim_start_matches(r"\\?\");
    git(owner, &["worktree", "add", "-b", branch, path]);
}

/// Makes `repo` a partial clone whose remote runs `git init fetched` in the repository.
pub fn partial_clone(repo: &Path) {
    for (key, value) in [
        ("core.repositoryFormatVersion", "1"),
        ("extensions.partialClone", "origin"),
        ("remote.origin.promisor", "true"),
        ("remote.origin.url", "ext::git init fetched"),
        ("protocol.ext.allow", "always"),
    ] {
        git(repo, &["config", key, value]);
    }
}
