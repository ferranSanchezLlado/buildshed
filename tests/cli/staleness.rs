//! `--older-than`: recently modified outputs are protected unless the age check is off.
//!
//! These tests call [`bin`] rather than [`crate::common::buildshed`], which turns the
//! age check off, so that they exercise the real default cutoff.

#[cfg(unix)]
use crate::common::age;
use crate::common::{ANY_AGE, bin, candidate_paths, cargo_project, jsonl, ok, scan_json};
use serde_json::Value;
use std::path::Path;
use tempfile::tempdir;

/// Rows of `buildshed scan --json <path>` with the default cutoff.
fn default_scan(path: &Path) -> Vec<Value> {
    jsonl(&ok(bin().args(["scan", "--json"]).arg(path)))
}

#[test]
fn fresh_output_is_protected_as_recently_modified_by_default() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    let rows = default_scan(tmp.path());
    assert!(candidate_paths(&rows).is_empty(), "{rows:?}");
    assert!(
        rows.iter().any(|row| row["type"] == "protected"
            && row["path"]["text"] == "target"
            && row["reason"] == "recently_modified"),
        "{rows:?}"
    );
}

#[test]
fn fresh_output_is_listed_as_recently_modified_with_verbose() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    assert_eq!(
        ok(bin().args(["scan", "-v"]).arg(tmp.path())),
        "PROTECTED  \"target\"  [modified within --older-than]\n0 candidates, 0 B\n"
    );
}

#[test]
fn fresh_output_is_a_candidate_with_older_than_zero() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    let rows = scan_json(tmp.path(), ANY_AGE);
    assert_eq!(candidate_paths(&rows), [Path::new("target")]);
}

#[cfg(unix)]
#[test]
fn output_untouched_for_30_days_is_a_candidate_by_default() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    age(&tmp.path().join("target"), 30);
    assert_eq!(
        candidate_paths(&default_scan(tmp.path())),
        [Path::new("target")]
    );
}
