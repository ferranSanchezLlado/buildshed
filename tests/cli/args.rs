//! Tool names and completions. Durations and sizes have unit tests in `src/cli.rs`.

use crate::common::{bin, ok, scan_accepts};

#[test]
fn only_rejects_unknown_tool() {
    assert!(!scan_accepts(&["--only", "no-such-tool"]));
}

#[test]
fn completions_print_scripts_for_zsh_and_bash() {
    for shell in ["zsh", "bash"] {
        let out = ok(bin().args(["completions", shell]));
        assert!(!out.trim().is_empty(), "completions {shell}");
    }
}
