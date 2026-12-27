//! Safety checks for local state that would be lost or altered by checkout removal.

use super::Candidate;
use crate::{
    Result,
    fs::{holds_only, present, read_regular},
    rules::versions::plain,
    vcs::{git, git::git_fed, git_marker, git_outputs, git_read},
};
use std::{ffi::OsStr, path::Path};

/// Files of a linked worktree that hold one commit and outlive what wrote them.
/// Claude Code notes there what it started the worktree from.
const COMMITS: [&str; 3] = ["CLAUDE_BASE", "ORIG_HEAD", "REBASE_HEAD"];

/// Return whether the checkout has no operation state or private data to preserve.
pub(super) fn is_safe(candidate: &Candidate) -> Result<bool> {
    let checkout = &candidate.checkout;
    let git_dir = &candidate.git_dir;
    // Most checkouts in use fail on status, so it runs before the other Git
    // queries. Clean filters must be ruled out first because status can run them.
    Ok(only_idle_metadata(git_dir)
        && ordinary_config(checkout)?
        && clean_status(checkout)?
        && ordinary_index(checkout)?
        && no_private_history(candidate)?)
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
    let log = read_regular(&git_dir.join("logs/HEAD"), 1 << 20).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    let mut actions = log
        .lines()
        .map(|line| line.split_once('\t').map_or("", |(_, action)| action));
    Ok(actions
        .next()
        .and_then(|action| action.strip_prefix("clone: from "))
        == Some(repository)
        && actions.all(|action| action.starts_with("checkout: "))
        && ordinary_config(checkout)?
        && clean_status(checkout)?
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
    let rule = |line: &[u8]| !line.trim_ascii().is_empty() && !line.starts_with(b"#");
    let rules = |text: Vec<u8>| text.split(|&byte| byte == b'\n').any(rule);
    // Some systems install Git without its templates.
    Ok(holds_only(git_dir, |name| CLONED.contains(&name))
        && (!present(&hooks)? || holds_only(&hooks, |name| name.ends_with(".sample")))
        && (!present(&info)? || holds_only(&info, |name| matches!(name, "exclude" | "refs")))
        && (!present(&exclude)? || !read_regular(&exclude, 1 << 20).is_none_or(rules)))
}

/// Accept only what Git writes for an idle linked worktree: removal deletes this
/// directory too, and Git's status does not look at it. Anything else is a lock,
/// an operation in progress, private configuration, or someone's own file.
fn only_idle_metadata(git_dir: &Path) -> bool {
    const IDLE: &[&str] = &[
        "AUTO_MERGE",
        "COMMIT_EDITMSG",
        "FETCH_HEAD",
        "HEAD",
        "commondir",
        "gitdir",
        "index",
        "logs",
        "refs",
    ];
    holds_only(git_dir, |name| {
        IDLE.contains(&name) || COMMITS.contains(&name)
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

/// Reject a sparse checkout, and configured clean filters that apply to indexed paths.
fn ordinary_config(checkout: &Path) -> Result<bool> {
    // `--get-regexp` misses names that are not valid UTF-8.
    let list = ["config", "--includes", "--null", "--list"];
    let config = git(checkout, &list, None)?;
    if !config.status.success() {
        return Ok(false);
    }
    // A name without a value stands for true.
    let settings = nul_fields(&config.stdout).map(|setting| {
        let end = setting.iter().position(|&byte| byte == b'\n');
        end.map_or((setting, &b"true"[..]), |end| {
            (&setting[..end], &setting[end + 1..])
        })
    });
    let mut sparse = settings
        .clone()
        .filter(|(key, _)| *key == b"core.sparsecheckout");
    if sparse
        .next_back()
        .is_some_and(|(_, value)| value != b"false")
    {
        return Ok(false);
    }
    let runs = |key: &&[u8]| {
        key.starts_with(b"filter.") && (key.ends_with(b".clean") || key.ends_with(b".process"))
    };

    // Status (including worktree remove's own status check) can run a clean
    // filter. An attribute pathspec checks which indexed paths use a driver
    // without running it, so a global LFS setup alone doesn't block cleanup.
    for key in settings.map(|(key, _)| key).filter(runs) {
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
fn nul_fields(bytes: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> + Clone {
    bytes
        .split(|&byte| byte == 0)
        .filter(|field| !field.is_empty())
}

/// Require no changes to tracked files and no untracked or ignored entries,
/// except buildshed's own log of outputs that go with the checkout, by name.
fn clean_status(checkout: &Path) -> Result<bool> {
    const LOG: &[u8] =
        b"!! .buildshed/.gitignore\0!! .buildshed/README.txt\0!! .buildshed/log.jsonl\0";
    let (status, output) = git_read(
        checkout,
        &[
            // On a case-sensitive filesystem, this hides an untracked `a` beside a tracked `A`.
            "-c",
            "core.ignoreCase=false",
            // These hide a change that kept the size and the modification time.
            "-c",
            "core.checkStat=default",
            "-c",
            "core.trustctime=true",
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
    Ok(status.success()
        && output.is_some_and(|output| {
            nul_fields(&output).all(|entry| nul_fields(LOG).any(|known| known == entry))
        }))
}

/// Reject private refs, and commits that only the metadata of this checkout names. What
/// the owner's reflogs name stays: those of the branches and stash are shared.
fn no_private_history(candidate: &Candidate) -> Result<bool> {
    let Candidate {
        checkout,
        git_dir,
        owner,
        ..
    } = candidate;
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
    let Some(commits) = own_commits(git_dir)? else {
        return Ok(false);
    };
    let missing = [
        "--no-replace-objects",
        "rev-list",
        "--max-count=1",
        "--single-worktree",
        // Pruned since.
        "--ignore-missing",
        "--stdin",
        "--not",
        "--all",
        "--reflog",
    ];
    let (status, found) = git_fed(owner, &missing, commits, 0)?;
    Ok(status.success() && found.is_some())
}

/// The commits that the files in `git_dir` name, a line each, or `None` if one of the
/// files is not as expected.
fn own_commits(git_dir: &Path) -> Result<Option<String>> {
    let log = git_dir.join("logs/HEAD");
    let mut names = Vec::new();
    for file in COMMITS.map(|name| git_dir.join(name)).iter().chain([&log]) {
        if !present(file)? {
            continue;
        }
        let Some(text) = read_regular(file, 16 << 20) else {
            return Ok(None);
        };
        for line in text.split(|&byte| byte == b'\n').filter(|l| !l.is_empty()) {
            // An entry of a reflog starts with the commits before and after it.
            let ids = if *file == log { 2 } else { 1 };
            for id in line.split(|&byte| byte == b' ').take(ids) {
                match std::str::from_utf8(id) {
                    Ok(id) if matches!(id.len(), 40 | 64) && plain(id, "") => {
                        names.push(id.to_owned())
                    }
                    _ => return Ok(None),
                }
            }
        }
    }
    // Zeros stand for none.
    names.retain(|id| id.bytes().any(|byte| byte != b'0'));
    names.sort_unstable();
    names.dedup();
    Ok(Some(names.join("\n") + "\n"))
}
