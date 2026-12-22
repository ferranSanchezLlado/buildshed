//! `--older-than`: recently modified outputs are protected unless the age check is off.
//!
//! These tests call [`bin`] rather than [`crate::common::buildshed`], which turns the
//! age check off, so that they exercise the real default cutoff.

#[cfg(unix)]
use crate::common::age;
use crate::common::{bin, candidate_paths, cargo_project, jsonl, ok};
use serde_json::Value;
use std::path::Path;
use tempfile::tempdir;

/// Rows of `buildshed scan --json <path>` with the default cutoff.
fn default_scan(path: &Path) -> Vec<Value> {
    jsonl(&ok(bin().arg("--json").arg(path)))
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
