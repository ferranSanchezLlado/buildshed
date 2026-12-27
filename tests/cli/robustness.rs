//! Trees buildshed must survive without harm: application bundles, unreadable
//! directories, deep nesting, and nested Git checkouts.

use crate::common::{
    candidate_paths, cargo_output, node_output, repo, run, run_ok, scan_json, write,
};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

/// `(path, reason)` of each protected row.
fn protected(rows: &[Value]) -> Vec<(PathBuf, String)> {
    rows.iter()
        .filter(|row| row["type"] == "protected")
        .map(|row| {
            (
                PathBuf::from(row["path"]["text"].as_str().unwrap()),
                row["reason"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// Every reported path, of any row type.
fn reported(rows: &[Value]) -> Vec<PathBuf> {
    rows.iter()
        .filter_map(|row| row["path"]["text"].as_str())
        .map(PathBuf::from)
        .collect()
}

/// A Python module with matching CPython bytecode in `dir`.
fn bytecode(dir: &Path) {
    write(&dir.join("module.py"), "");
    write(&dir.join("__pycache__/module.cpython-311.pyc"), "");
}

#[test]
fn application_bundles_are_never_entered() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    // macOS layout, as Electron ships it.
    let mac = root.join("Foo.app");
    write(&mac.join("Contents/Info.plist"), "");
    write(&mac.join("Contents/Resources/app.asar"), vec![b'x'; 4096]);
    bytecode(&mac.join("Contents/Resources/lib"));
    // iOS (flat) layout and a nested plug-in bundle name.
    let flat = root.join("Flat.appex");
    write(&flat.join("Info.plist"), "");
    write(&flat.join("big.bin"), vec![b'x'; 4096]);
    // Without bundle evidence, the name alone protects nothing.
    let plain = root.join("plain.app");
    bytecode(&plain);

    let rows = scan_json(root, &["--large", "1KiB", "--compress=1"]);
    let mut kept = protected(&rows);
    kept.sort();
    let bundle = "application_bundle".to_owned();
    assert_eq!(
        kept,
        [
            (PathBuf::from("Flat.appex"), bundle.clone()),
            (PathBuf::from("Foo.app"), bundle)
        ],
        "{rows:?}"
    );
    assert_eq!(
        candidate_paths(&rows),
        [Path::new("plain.app").join("__pycache__")]
    );
    // Nothing beneath a bundle is reported.
    assert!(
        reported(&rows)
            .iter()
            .all(|path| path.components().count() == 1
                || !(path.starts_with("Foo.app") || path.starts_with("Flat.appex"))),
        "{rows:?}"
    );
    let report = run_ok("scan", root, &["-v"]);
    assert!(
        report.contains("\"Foo.app\"  [application bundle]"),
        "{report}"
    );

    run_ok("clean", root, &["--large", "1KiB", "--compress=1"]);
    assert!(mac.join("Contents/Resources/app.asar").is_file());
    assert!(!mac.join("Contents/Resources/app.asar.zst").exists());
    assert!(mac.join("Contents/Resources/lib/__pycache__").is_dir());
    assert!(flat.join("big.bin").is_file());
    assert!(!plain.join("__pycache__").exists());
}

#[test]
fn what_was_released_stays_without_what_it_was_built_from() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_output(root, 16);
    for profile in ["debug", "release"] {
        for file in [".cargo-lock", ".fingerprint/a", "deps/a", "build/a"] {
            write(&root.join("target").join(profile).join(file), "");
        }
    }
    let built = root.join("target/release/bundle/macos/Foo.app/Contents/Info.plist");
    write(&built, "");
    run_ok("clean", root, &["--older-than", "0"]);
    for (path, stays) in [
        ("debug", false),
        ("release/deps", false),
        ("release/build", false),
        ("release/app", true),
    ] {
        assert_eq!(root.join("target").join(path).exists(), stays, "{path}");
    }
    assert!(built.exists());
}

#[test]
fn candidate_accepts_absolute_and_lexically_equivalent_spellings() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_output(&root.join("app"), 16);
    node_output(&root.join("web"), 16);
    let sep = std::path::MAIN_SEPARATOR;

    // Neither `..` nor a different letter case selects anything.
    for bad in ["web/../web/node_modules", "WEB/node_modules"] {
        let output = run("clean", root, &["--candidate", bad]);
        assert!(!output.status.success(), "accepted {bad}");
        assert!(root.join("web/node_modules").exists());
    }

    // The temporary root may be reached through a link (macOS `/var`);
    // both its given and canonical spellings work.
    let absolute = format!("{}{sep}{sep}app{sep}target{sep}", root.display());
    let relative = format!(".{sep}web{sep}{sep}node_modules{sep}");
    run_ok(
        "clean",
        root,
        &["--candidate", &absolute, "--candidate", &relative],
    );
    assert!(!root.join("app/target").exists());
    assert!(!root.join("web/node_modules").exists());

    cargo_output(&root.join("app"), 16);
    let canonical = root.canonicalize().unwrap().join("app").join("target");
    run_ok("clean", root, &["--candidate", canonical.to_str().unwrap()]);
    assert!(!root.join("app/target").exists());
}

#[test]
fn nested_checkouts_are_reported_once() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("project");
    repo(&root);
    fs::write(root.join(".git/info/exclude"), "target/\n").unwrap();
    // A submodule-style checkout: its outputs belong to a scan of it.
    let sub = root.join("vendor/sub");
    write(&sub.join(".git"), "gitdir: ../../.git/modules/sub\n");
    cargo_output(&sub, 16);
    // A linked worktree of the project is reported as a worktree only.
    let worktree = root.join("wt");
    crate::common::linked(&root, &worktree, "topic");

    let rows = scan_json(&root, &[]);
    let paths = reported(&rows);
    let sub_path = Path::new("vendor").join("sub");
    assert!(
        protected(&rows).contains(&(sub_path.clone(), "separate_checkout".to_owned())),
        "{rows:?}"
    );
    assert_eq!(paths.iter().filter(|path| **path == sub_path).count(), 1);
    assert_eq!(
        paths.iter().filter(|path| path.ends_with("wt")).count(),
        1,
        "{rows:?}"
    );
    assert!(
        !paths
            .iter()
            .any(|path| path.starts_with(&sub_path) && *path != sub_path)
    );
    let report = run_ok("scan", &root, &["-v"]);
    assert!(
        report.contains("[separate Git checkout; scan it directly]"),
        "{report}"
    );
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Permission checks do not apply to root, as in the Linux test container.
    fn privileged() -> bool {
        unsafe { libc::geteuid() == 0 }
    }

    fn chmod(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn unreadable_directories_are_protected_and_the_scan_continues() {
        if privileged() {
            return;
        }
        let temp = tempdir().unwrap();
        let root = temp.path();
        cargo_output(&root.join("app"), 16);
        cargo_output(&root.join("partial"), 16);
        cargo_output(&root.join("unlistable"), 16);
        write(&root.join("locked/file"), "");
        write(&root.join("unsearchable/file"), "");
        write(&root.join("partial/target/release/secret/file"), "");
        let locked = [
            (root.join("locked"), 0o000),
            (root.join("unsearchable"), 0o600),
            (root.join("partial/target/release/secret"), 0o000),
            (root.join("unlistable/target"), 0o311),
        ];
        for (path, mode) in &locked {
            chmod(path, *mode);
        }

        let output = run("scan", root, &["--json"]);
        let clean = run("clean", root, &[]);
        for (path, _) in &locked {
            chmod(path, 0o755);
        }
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let rows = crate::common::jsonl(&String::from_utf8(output.stdout).unwrap());
        let mut kept = protected(&rows);
        kept.sort();
        let unreadable = "unreadable".to_owned();
        assert_eq!(
            kept,
            [
                (PathBuf::from("locked"), unreadable.clone()),
                (PathBuf::from("partial/target"), unreadable.clone()),
                (PathBuf::from("unlistable/target"), unreadable.clone()),
                (PathBuf::from("unsearchable"), unreadable),
            ]
        );
        assert_eq!(candidate_paths(&rows), [Path::new("app/target")]);
        assert!(clean.status.success());
        assert!(!root.join("app/target").exists());
        assert!(root.join("partial/target/release/secret/file").exists());
        assert!(root.join("partial/target/release/app").exists());
    }

    #[test]
    fn an_unreadable_root_fails_with_its_path() {
        if privileged() {
            return;
        }
        let temp = tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        chmod(&root, 0o000);
        let output = run("scan", &root, &["-v"]);
        chmod(&root, 0o755);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        let expected = format!("{:?}: Permission denied", root.canonicalize().unwrap());
        assert!(stderr.contains(&expected), "{stderr}");
    }

    /// `buildshed <args>` under `ulimit <limit>`.
    fn limited(limit: &str, args: &[&str]) -> std::process::Output {
        std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("ulimit {limit} 64 && exec \"$0\" \"$@\""))
            .arg(env!("CARGO_BIN_EXE_buildshed"))
            .args(args)
            .output()
            .unwrap()
    }

    #[test]
    fn deep_trees_do_not_exhaust_file_descriptors() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        cargo_output(root, 16);
        let mut plain = root.join("plain");
        let mut output = root.join("target/deep");
        for _ in 0..300 {
            plain.push("d");
            output.push("d");
        }
        write(&plain.join("file"), "x");
        write(&output.join("file"), "x");
        let root_arg = root.to_str().unwrap();

        // Both limits: discovery and sizing must not hold a handle per level.
        let scan = limited("-n", &[root_arg, "--older-than=0", "--json"]);
        assert!(
            scan.status.success(),
            "{}",
            String::from_utf8_lossy(&scan.stderr)
        );
        let rows = crate::common::jsonl(&String::from_utf8(scan.stdout).unwrap());
        assert_eq!(candidate_paths(&rows), [Path::new("target")]);

        // Soft limit only: removal needs a handle per level, so buildshed raises it.
        let clean = limited("-S -n", &["clean", root_arg, "--older-than=0", "--yes"]);
        assert!(
            clean.status.success(),
            "{}",
            String::from_utf8_lossy(&clean.stderr)
        );
        assert!(!root.join("target").exists());
        assert!(plain.join("file").exists());
    }
}

#[cfg(unix)]
#[test]
fn a_clean_cut_short_by_a_closed_pipe_fails() {
    let temp = tempfile::tempdir().unwrap();
    for name in ["a", "b"] {
        crate::common::cargo_project(&temp.path().join(name));
    }
    let mut child = crate::common::buildshed("clean", temp.path(), &[])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Read the preview, which ends with its count, and leave.
    let mut stdout = child.stdout.take().unwrap();
    let mut seen = Vec::new();
    while !seen.ends_with(b"\n") || !String::from_utf8_lossy(&seen).contains("2 candidates") {
        let mut byte = [0];
        std::io::Read::read_exact(&mut stdout, &mut byte).unwrap();
        seen.push(byte[0]);
    }
    drop(stdout);
    let output = child.wait_with_output().unwrap();
    let kept = ["a", "b"].map(|name| temp.path().join(name).join("target").exists());
    // Both lines may have been written before the pipe closed.
    assert!(!output.status.success() || kept == [false; 2], "{output:?}");
}
