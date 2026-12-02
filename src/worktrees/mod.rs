//! Verify linked-checkout registration and cleanliness before asking Git to
//! remove the checkout without `--force`. The branch stays in the owner repository.

mod registration;
mod safety;
#[cfg(test)]
mod tests;

use crate::{
    Result,
    tree::{self, Measurement, TreeKind, contains_working_directory},
    vcs::git,
};
use std::path::{Path, PathBuf};
use std::{
    fs,
    time::{Duration, SystemTime},
};

#[derive(Debug, PartialEq)]
/// A registered checkout verified as safe for non-forced removal.
pub(crate) struct Candidate {
    /// Branch retained in the owner repository after removal.
    pub(crate) branch: String,
    /// Registered commit identifier.
    head: Vec<u8>,
    /// Canonical path of the linked checkout.
    checkout: PathBuf,
    /// Canonical path of the owning worktree.
    owner: PathBuf,
    /// Canonical per-worktree Git metadata directory.
    git_dir: PathBuf,
    identity: tree::Identity,
}

/// Inspect `checkout` and return it only when its registration and contents are safe.
pub(crate) fn inspect(root: &Path, checkout: &Path) -> Result<Option<Candidate>> {
    let Some(candidate) = registration::inspect(root, checkout)? else {
        return Ok(None);
    };
    Ok(safety::is_safe(&candidate)?.then_some(candidate))
}

/// Return a safe candidate only when `path` can be removed from under `root`.
pub(crate) fn removable(root: &Path, path: &Path) -> Result<Option<Candidate>> {
    if path == root
        || !path
            .join(".git")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
    {
        return Ok(None);
    }
    let Some(candidate) = inspect(root, path)? else {
        return Ok(None);
    };
    // Git also removes this checkout's registration in the owner's metadata.
    if tree::kept_by_ancestor(&candidate.git_dir)?
        || tree::kept_by_ancestor(&candidate.owner)?
        || matches!(
            tree::tree_size(&candidate.git_dir, TreeKind::Contents)?,
            Measurement::Protected(_)
        )
    {
        return Ok(None);
    }
    let parent = path.parent().ok_or("missing checkout parent")?;
    if contains_working_directory(path)? || !crate::vcs::untracked_in_ancestors(parent, path)? {
        return Ok(None);
    }
    Ok(Some(candidate))
}

/// Revalidate `expected` and ask Git to remove the checkout without force.
pub(crate) fn remove(root: &Path, checkout: &Path, expected: &Candidate) -> Result<()> {
    if removable(root, checkout)?.as_ref() != Some(expected) {
        return Err(
            format!("Git worktree changed or is no longer safe to remove: {checkout:?}").into(),
        );
    }
    let output = git(
        &expected.owner,
        &["worktree", "remove", "--"],
        Some(expected.checkout.as_os_str()),
    )?;
    if !output.status.success() {
        return Err(format!(
            "git worktree remove failed at {checkout:?}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    Ok(())
}

/// Project-centric listing: Git registrations are discovered from ROOT, including
/// checkouts outside its directory. Age is only a conservative mtime proxy.
pub(crate) fn project_command(root: &Path, clean: bool, days: u64) -> Result<()> {
    let requested = root.canonicalize()?;
    let listing = git(&requested, &["worktree", "list", "--porcelain", "-z"], None)?;
    if !listing.status.success() {
        return Err("git worktree list failed".into());
    }
    // Porcelain records are NUL-delimited and separated by empty fields. The
    // first record identifies the registered main checkout, independent of ROOT.
    let mut fields = listing.stdout.split(|b| *b == 0);
    let mut owner = None;
    for field in fields.by_ref() {
        if field.is_empty() {
            break;
        }
        if let Some(path) = field
            .strip_prefix(b"worktree ")
            .and_then(registration::git_path)
        {
            owner = path.canonicalize().ok();
        }
    }
    let Some(owner) = owner else {
        return Err("could not identify registered main worktree".into());
    };
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(days.saturating_mul(86400)))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut record = Vec::new();
    for field in fields {
        if field.is_empty() {
            if !record.is_empty() {
                project_record(&owner, &requested, &record, clean, days, cutoff)?;
                record.clear();
            }
        } else {
            record.push(field);
        }
    }
    if !record.is_empty() {
        project_record(&owner, &requested, &record, clean, days, cutoff)?;
    }
    Ok(())
}

fn project_record(
    owner: &Path,
    requested: &Path,
    record: &[&[u8]],
    clean: bool,
    days: u64,
    cutoff: SystemTime,
) -> Result<()> {
    let Some(raw) = record
        .first()
        .and_then(|f| f.strip_prefix(b"worktree "))
        .and_then(registration::git_path)
    else {
        return Ok(());
    };
    let shown = raw;
    let path = raw.canonicalize().ok();
    let Some(path) = path else {
        println!("KEEP {:?} (unavailable; registration retained)", shown);
        return Ok(());
    };
    if path == owner {
        return Ok(());
    }
    let disposition = || -> Result<std::result::Result<Candidate, &'static str>> {
        if requested.starts_with(&path) || contains_working_directory(&path)? {
            return Ok(Err("contains current working directory"));
        }
        let Some(candidate) = removable(owner, &path)? else {
            return Ok(Err(
                "dirty, locked, detached, current, or unsafe registration",
            ));
        };
        if candidate.owner != owner || tree::kept_by_ancestor(&path)? {
            return Ok(Err("different owner or keep marker"));
        }
        if !tree::check_root_boundary(&path)?
            || !matches!(
                tree::tree_size(&path, TreeKind::LinkedCheckoutRoot)?,
                Measurement::Bytes(_)
            )
        {
            return Ok(Err(
                "filesystem boundary, nested administration, or keep marker",
            ));
        }
        if activity_time(&candidate)? > cutoff {
            return Ok(Err("recent activity"));
        }
        Ok(Ok(candidate))
    };
    match disposition()? {
        Err(reason) => println!("KEEP {:?} ({reason})", shown),
        Ok(candidate) => {
            println!(
                "WORKTREE {:?} (branch {}; newest observed checkout/index/HEAD/reflog/branch-ref mtime >= {days} days)",
                path, candidate.branch
            );
            if clean {
                if disposition()?.ok().as_ref() != Some(&candidate) {
                    println!("KEEP {:?} (changed during revalidation)", path);
                    return Ok(());
                }
                let output = git(owner, &["worktree", "remove", "--"], Some(path.as_os_str()))?;
                if !output.status.success() {
                    return Err(format!(
                        "git worktree remove failed: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    )
                    .into());
                }
                println!("REMOVED {:?}", path);
            }
        }
    }
    Ok(())
}

/// Git has no dependable last-use timestamp; take the newest available mtime
/// so recent checkout, index, HEAD, reflog, or branch activity keeps the tree.
fn activity_time(candidate: &Candidate) -> std::io::Result<SystemTime> {
    let mut newest = fs::metadata(&candidate.checkout)?.modified()?;
    let common = candidate.git_dir.parent().and_then(Path::parent);
    let mut paths = vec![
        candidate.git_dir.join("index"),
        candidate.git_dir.join("HEAD"),
        candidate.git_dir.join("logs/HEAD"),
    ];
    if let Some(common) = common {
        paths.push(common.join("refs/heads").join(&candidate.branch));
        paths.push(common.join("logs/refs/heads").join(&candidate.branch));
    }
    for path in paths {
        match fs::metadata(path) {
            Ok(metadata) => newest = newest.max(metadata.modified()?),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
            Err(err) => return Err(err),
        }
    }
    Ok(newest)
}

/// Check that a Git command succeeds and emits exactly the expected bytes.
fn git_outputs(checkout: &Path, args: &[&str], expected: &[u8]) -> Result<bool> {
    if expected.is_empty() {
        let (status, has_output) = crate::vcs::git_has_output(checkout, args, None)?;
        return Ok(status.success() && !has_output);
    }
    let output = git(checkout, args, None)?;
    Ok(output.status.success() && output.stdout == expected)
}
