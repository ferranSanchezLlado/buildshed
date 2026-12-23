//! Safety checks for local state that would be lost or altered by checkout removal.

use super::Candidate;
use crate::{
    Result,
    fs::present,
    vcs::{git, git_marker, git_outputs, git_read},
};
use std::{ffi::OsStr, path::Path};

/// Return whether the checkout has no operation state or private data to preserve.
pub(super) fn is_safe(candidate: &Candidate) -> Result<bool> {
    let checkout = &candidate.checkout;
    let git_dir = &candidate.git_dir;
    // Most checkouts in use fail on status, so it runs before the other Git
    // queries. Clean filters must be ruled out first because status can run them.
    Ok(only_idle_metadata(git_dir)?
        && no_external_filters(checkout)?
        && clean_status(checkout)?
        && not_sparse(checkout)?
        && ordinary_index(checkout)?
        && no_private_history(checkout, git_dir)?)
}

/// Return whether `checkout` is a clone of `repository` that holds nothing else:
/// no change, no submodule, no linked worktree, no hook or exclude rule, and nothing
/// its remote did not have.
pub(crate) fn untouched_clone(checkout: &Path, repository: &str) -> Result<bool> {
    let git_dir = checkout.join(".git");
    // Checked first: without a repository here, Git would answer for one above.
    if !git_marker(checkout)?.is_some_and(|marker| marker.is_dir()) || !as_cloned(&git_dir)? {
        return Ok(false);
    }
    // Commits, stashes and resets all leave an entry, and none is older than the clone's.
    let log = std::fs::read_to_string(git_dir.join("logs/HEAD"))?;
    let mut actions = log
        .lines()
        .map(|line| line.split_once('\t').map_or("", |(_, action)| action));
    Ok(actions
        .next()
        .and_then(|action| action.strip_prefix("clone: from "))
        == Some(repository)
        && actions.all(|action| action.starts_with("checkout: "))
        && no_external_filters(checkout)?
        && clean_status(checkout)?
        && not_sparse(checkout)?
        && ordinary_index(checkout)?
        && git_outputs(
            checkout,
            &[
                "--no-replace-objects",
                "rev-list",
                "--max-count=1",
                "--all",
                "--reflog",
                "--not",
                "--remotes",
                "--tags",
            ],
            b"",
        )?)
}

/// Accept only what Git writes for a clone that is not in use, and from its templates.
fn as_cloned(git_dir: &Path) -> Result<bool> {
    const CLONED: &[&str] = &[
        "FETCH_HEAD",
        "HEAD",
        "branches",
        "config",
        "description",
        "hooks",
        "index",
        "info",
        "logs",
        "objects",
        "packed-refs",
        "refs",
        "shallow",
    ];
    let (hooks, info) = (git_dir.join("hooks"), git_dir.join("info"));
    let exclude = info.join("exclude");
    let rule = |line: &str| !line.trim().is_empty() && !line.starts_with('#');
    // Some systems install Git without its templates.
    Ok(holds_only(git_dir, |name| CLONED.contains(&name))?
        && (!present(&hooks)? || holds_only(&hooks, |name| name.ends_with(".sample"))?)
        && (!present(&info)? || holds_only(&info, |name| matches!(name, "exclude" | "refs"))?)
        && (!present(&exclude)? || !std::fs::read_to_string(exclude)?.lines().any(rule)))
}

/// Whether every entry of `dir` has an `expected` name.
fn holds_only(dir: &Path, expected: impl Fn(&str) -> bool) -> Result<bool> {
    for entry in std::fs::read_dir(dir)? {
        if !entry?.file_name().to_str().is_some_and(&expected) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Accept only what Git writes for an idle linked worktree: removal deletes this
/// directory too, and Git's status does not look at it. Anything else is a lock,
/// an operation in progress, private configuration, or someone's own file.
fn only_idle_metadata(git_dir: &Path) -> Result<bool> {
    const IDLE: &[&str] = &[
        "COMMIT_EDITMSG",
        "FETCH_HEAD",
        "HEAD",
        "ORIG_HEAD",
        "commondir",
        "gitdir",
        "index",
        "logs",
        "refs",
    ];
    holds_only(git_dir, |name| IDLE.contains(&name))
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
            // `--get-regexp` misses names that are not valid UTF-8.
            "--list",
        ],
        None,
    )?;
    if !config.status.success() {
        return Ok(false);
    }
    let runs = |key: &&[u8]| {
        key.starts_with(b"filter.") && (key.ends_with(b".clean") || key.ends_with(b".process"))
    };

    // Status (including worktree remove's own status check) can run a clean
    // filter. An attribute pathspec checks which indexed paths use a driver
    // without running it, so a global LFS setup alone doesn't block cleanup.
    for key in nul_fields(&config.stdout).filter(runs) {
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

/// Require no changes to tracked files and no untracked or ignored entries,
/// except buildshed's own log of outputs that go with the checkout.
fn clean_status(checkout: &Path) -> Result<bool> {
    const LOG: &[u8] = b"!! .buildshed/.gitignore\0!! .buildshed/log.jsonl\0";
    let (status, output) = git_read(
        checkout,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            // An ignored directory is reported without looking inside.
            "--ignored=matching",
            // Looking into one would run its own filters; `ordinary_index` rejects them all.
            "--ignore-submodules=dirty",
        ],
        None,
        LOG.len(),
    )?;
    Ok(status.success() && output.is_some_and(|output| output.is_empty() || output == LOG))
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
