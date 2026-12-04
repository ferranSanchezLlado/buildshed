//! Safety checks for local state that would be lost or altered by checkout removal.

use super::Candidate;
use crate::{
    Result,
    fs::present,
    vcs::{git, git_outputs, git_read},
};
use std::{ffi::OsStr, path::Path};

/// Return whether the checkout has no operation state or private data to preserve.
pub(super) fn is_safe(candidate: &Candidate) -> Result<bool> {
    let checkout = &candidate.checkout;
    let git_dir = &candidate.git_dir;
    // Most checkouts in use fail on status, so it runs before the other Git
    // queries. Clean filters must be ruled out first because status can run them.
    Ok(no_operation_state(git_dir)?
        && no_private_files(git_dir)?
        && no_external_filters(checkout)?
        && clean_status(checkout)?
        && not_sparse(checkout)?
        && ordinary_index(checkout)?
        && no_private_history(checkout, git_dir)?)
}

/// Reject metadata indicating an in-progress Git operation or lock.
fn no_operation_state(git_dir: &Path) -> Result<bool> {
    for state in [
        "locked",
        "index.lock",
        "HEAD.lock",
        "MERGE_HEAD",
        "MERGE_AUTOSTASH",
        "MERGE_MODE",
        "MERGE_MSG",
        "AUTO_MERGE",
        "SQUASH_MSG",
        "REBASE_HEAD",
        "rebase-apply",
        "rebase-merge",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "sequencer",
        "BISECT_START",
        "BISECT_LOG",
    ] {
        if present(&git_dir.join(state))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Reject per-worktree configuration and sparse-checkout files.
fn no_private_files(git_dir: &Path) -> Result<bool> {
    for path in [
        "config.worktree",
        "config.worktree.lock",
        "info/sparse-checkout",
        "info/sparse-checkout.lock",
    ] {
        if present(&git_dir.join(path))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Reject a checkout with sparse checkout enabled in its configuration.
fn not_sparse(checkout: &Path) -> Result<bool> {
    let config = git(
        checkout,
        &["config", "--bool", "--get", "core.sparseCheckout"],
        None,
    )?;
    Ok(config.stderr.is_empty()
        && match config.status.code() {
            Some(0) => config.stdout == b"false\n",
            Some(1) => config.stdout.is_empty(),
            _ => false,
        })
}

/// Ensure the index has no hidden entries or submodules.
fn ordinary_index(checkout: &Path) -> Result<bool> {
    let index = git(checkout, &["ls-files", "-v", "--stage", "-z"], None)?;
    // An ordinary entry is tagged H. Lowercase marks assume-unchanged, S
    // marks skip-worktree, and mode 160000 records a submodule.
    Ok(index.status.success()
        && nul_fields(&index.stdout)
            .all(|entry| entry.starts_with(b"H ") && !entry.starts_with(b"H 160000 ")))
}

/// Reject configured clean filters that apply to indexed paths.
fn no_external_filters(checkout: &Path) -> Result<bool> {
    let config = git(
        checkout,
        &[
            "config",
            "--includes",
            "--null",
            "--name-only",
            "--get-regexp",
            r"^filter\..*\.(clean|process)$",
        ],
        None,
    )?;
    match config.status.code() {
        Some(1) if config.stdout.is_empty() && config.stderr.is_empty() => return Ok(true),
        Some(0) => {}
        _ => return Ok(false),
    }

    // Status (including worktree remove's own status check) can run a clean
    // filter. An attribute pathspec checks which indexed paths use a driver
    // without running it, so a global LFS setup alone doesn't block cleanup.
    for key in nul_fields(&config.stdout) {
        let Some(driver) = filter_driver(key) else {
            return Ok(false);
        };
        let pathspec = format!(":(top,attr:filter={driver})");
        let (status, files) = git_read(
            checkout,
            &["ls-files", "-z", "--"],
            Some(OsStr::new(&pathspec)),
            0,
        )?;
        if !status.success() || files.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Parse a clean/process filter config key into a safe driver name.
fn filter_driver(key: &[u8]) -> Option<&str> {
    let key = key.strip_prefix(b"filter.")?;
    let driver = key
        .strip_suffix(b".clean")
        .or_else(|| key.strip_suffix(b".process"))?;
    let driver = std::str::from_utf8(driver).ok()?;
    // Do not interpolate names that could change the attribute pathspec syntax.
    if driver.is_empty()
        || !driver
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
    {
        return None;
    }
    Some(driver)
}

/// Split NUL-delimited output into nonempty fields.
fn nul_fields(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|&byte| byte == 0)
        .filter(|field| !field.is_empty())
}

/// Require no changes to tracked files and no untracked or ignored entries.
fn clean_status(checkout: &Path) -> Result<bool> {
    git_outputs(
        checkout,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignored",
            "--ignore-submodules=none",
        ],
        b"",
    )
}

/// Reject private refs or reflog-only commits that removal would discard.
fn no_private_history(checkout: &Path, git_dir: &Path) -> Result<bool> {
    if !git_outputs(
        checkout,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/bisect",
            "refs/worktree",
            "refs/rewritten",
        ],
        b"",
    )? {
        return Ok(false);
    }

    // HEAD's reflog disappears with the worktree. This also checks shared
    // reflogs conservatively; keep the checkout if any contain unreferenced work.
    let mut history = vec![
        "--no-replace-objects",
        "rev-list",
        "--max-count=1",
        "--single-worktree",
        "--reflog",
    ];
    if present(&git_dir.join("ORIG_HEAD"))? {
        history.push("ORIG_HEAD");
    }
    history.extend(["--not", "--all"]);
    git_outputs(checkout, &history, b"")
}
