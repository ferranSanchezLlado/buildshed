//! Legacy quarantine restoration, including retries and conflicting destinations.

use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const MANIFEST: &str = "archive-clean-recovery.json";

fn manifest(dir: &Path, root: &Path, paths: &[&Path]) {
    let items: Vec<_> = paths
        .iter()
        .map(|path| serde_json::json!({ "path": path, "bytes": 1, "rebuild": "test" }))
        .collect();
    let data = serde_json::json!({ "root": root.canonicalize().unwrap(), "items": items });
    fs::write(dir.join(MANIFEST), serde_json::to_vec(&data).unwrap()).unwrap();
}

fn restore(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg("restore")
        .arg(dir)
        .output()
        .unwrap()
}

#[test]
fn restore_continues_past_a_conflict_and_can_be_retried() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    let recovery = temp.path().join("recovery");
    fs::create_dir_all(root.join("blocked")).unwrap();
    fs::create_dir(root.join("never-moved")).unwrap();
    fs::create_dir_all(recovery.join("0")).unwrap();
    fs::create_dir(recovery.join("1")).unwrap();
    fs::write(recovery.join("0/original"), b"blocked").unwrap();
    fs::write(recovery.join("1/original"), b"ready").unwrap();
    manifest(
        &recovery,
        &root,
        &[
            Path::new("blocked"),
            Path::new("ready"),
            Path::new("never-moved"),
        ],
    );

    let output = restore(&recovery);
    assert!(!output.status.success(), "{output:?}");
    assert!(root.join("blocked").is_dir());
    assert!(!root.join("blocked/original").exists());
    assert!(recovery.join("0/original").is_file());
    assert_eq!(fs::read(root.join("ready/original")).unwrap(), b"ready");
    assert!(!recovery.join("1").exists());

    fs::remove_dir(root.join("blocked")).unwrap();
    let output = restore(&recovery);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read(root.join("blocked/original")).unwrap(), b"blocked");
}

#[test]
fn malformed_later_entries_are_rejected_before_the_first_move() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    let recovery = temp.path().join("recovery");
    fs::create_dir(&root).unwrap();
    fs::create_dir_all(recovery.join("0")).unwrap();
    fs::write(recovery.join("0/original"), b"untouched").unwrap();

    for invalid in [
        Path::new("../outside").to_owned(),
        Path::new("first").to_owned(),
        Path::new("first").join("nested"),
    ] {
        manifest(&recovery, &root, &[Path::new("first"), &invalid]);
        let output = restore(&recovery);
        assert!(!output.status.success(), "{output:?}");
        assert!(recovery.join("0/original").is_file());
        assert!(!root.join("first").exists());
    }
}

#[cfg(unix)]
#[test]
fn restore_rejects_symlink_slots_and_symlink_destination_parents() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    let recovery = temp.path().join("recovery");
    let outside = temp.path().join("outside");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::create_dir_all(recovery.join("1")).unwrap();
    fs::create_dir(recovery.join("2")).unwrap();
    symlink(&outside, recovery.join("0")).unwrap();
    symlink(&outside, root.join("redirect")).unwrap();
    manifest(
        &recovery,
        &root,
        &[
            Path::new("first"),
            Path::new("redirect/nested"),
            Path::new("ready"),
        ],
    );

    let output = restore(&recovery);
    assert!(!output.status.success(), "{output:?}");
    assert!(recovery.join("0").is_symlink());
    assert!(!root.join("first").exists());
    assert!(recovery.join("1").is_dir());
    assert!(!outside.join("nested").exists());
    assert!(root.join("ready").is_dir());
}
