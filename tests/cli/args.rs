//! Argument validation: durations, sizes, tool names and retired flags.

use crate::common::{bin, cargo_project, ok, run, scan_accepts};
use tempfile::tempdir;

#[test]
fn older_than_takes_hours_days_or_weeks_and_rejects_bare_numbers() {
    for dur in ["0", "12h", "7d", "2w"] {
        assert!(scan_accepts(&["--older-than", dur]), "--older-than {dur}");
    }
    for dur in ["7", "7m", "-1d"] {
        assert!(!scan_accepts(&["--older-than", dur]), "--older-than {dur}");
        assert!(
            !scan_accepts(&[&format!("--older-than={dur}")]),
            "--older-than={dur}"
        );
    }
}

#[test]
fn large_takes_a_unit_size_and_rejects_bare_or_unknown_units() {
    for size in ["50MiB", "1GB", "0"] {
        assert!(scan_accepts(&["--large", size]), "--large {size}");
    }
    for size in ["1", "50", "50XB", "1.5MiB", "1PiB"] {
        assert!(!scan_accepts(&["--large", size]), "--large {size}");
    }
}

#[test]
fn only_rejects_unknown_tool() {
    assert!(!scan_accepts(&["--only", "no-such-tool"]));
}

#[test]
fn retired_flags_are_rejected_without_deleting_anything() {
    for flags in [
        &["--largest", "1"][..],
        &["--by-directory"],
        &["--large-mib", "1"],
        &["--older-than-days", "1"],
        &["--compress-large"],
        &["--compress-large=3"],
    ] {
        assert!(!scan_accepts(flags), "accepted {flags:?}");
    }
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    assert!(!run("clean", tmp.path(), &["--json"]).status.success());
    assert!(tmp.path().join("target/release/app").is_file());
}

#[test]
fn completions_print_scripts_for_zsh_and_bash() {
    for shell in ["zsh", "bash"] {
        let out = ok(bin().args(["completions", shell]));
        assert!(!out.trim().is_empty(), "completions {shell}");
    }
}
