//! Stale linked Git checkouts, removed by `git worktree remove` without
//! `--force`. The branch stays in the owner repository.
//!
//! [`inspect_registered`] checks, in order, cheapest first:
//!
//! ```text
//!  1. not the owner, the scan root, or an ancestor of either; canonical  else Retained
//!  2. on the same filesystem as its parent                    else FilesystemBoundary
//!  3. does not contain the working directory                    else WorkingDirectory
//!  4. no keep marker above the checkout or the owner                  else KeepMarker
//!  5. checkout mtime older than the cutoff                      else RecentlyModified
//!  6. no opaque `.git` file (worktree, submodule) above it  else VersionControlMetadata
//!  7. Git's metadata agrees with the registration                      else Retained
//!  8. its git dir: no keep marker above, no boundary up to the owner     else …
//!  9. no recent activity in the index, HEAD, reflogs or branch   else RecentlyModified
//! 10. no enclosing repository tracks it                 else VersionControlMetadata
//! 11. its git dir sizes without a protection                         else the reason
//! 12. clean: no operation, private config, filters or changes  else ChangedWorktree
//! 13. the checkout sizes without a protection                              Eligible
//! ```
//!
//! [`Measured::remove`] repeats the whole list just before invoking Git.

mod registration;
mod safety;
#[cfg(test)]
mod tests;

use crate::{
    Result,
    fs::{
        Identity, check_root_boundary, contains_working_directory, is_canonical,
        tree::{self, Measurement, TreeKind},
    },
    protection::{Cutoff, Protection, check_scan_root, kept_by_ancestor},
    vcs::{
        git::{git_command, spawn},
        git_marker, opaque_checkout,
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::SystemTime,
};

/// A registered checkout verified as safe for non-forced removal.
#[derive(Debug, PartialEq)]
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
    identity: Identity,
    git_identity: Identity,
}

/// A Git-managed deletion and its measured size.
#[derive(Debug, PartialEq)]
pub(crate) struct Measured {
    candidate: Candidate,
    pub(crate) bytes: u64,
}

/// A checkout whose `.git` is a file (a linked worktree or a submodule),
/// named directly as the scan root and confirmed by Git as its own top level.
#[derive(PartialEq)]
pub(crate) struct CheckoutRoot {
    identity: Identity,
    git_identity: Identity,
}

/// A linked worktree whose outputs are cleaned along with its owner's.
#[derive(PartialEq)]
pub(crate) struct LinkedWorktree {
    /// Canonical path of the main worktree.
    pub(crate) owner: PathBuf,
    checkout: CheckoutRoot,
}

/// The outcome of [`inspect_registered`].
pub(crate) enum Inspection {
    Eligible(Measured),
    /// Reported as protected, with the reason.
    Protected(Protection),
    /// Silently kept: not ordinary, or not ours to judge.
    Retained,
}

pub(super) use registration::physical_git_paths;
pub(crate) use registration::{
    Registration, belongs, can_repair, checkout_root, checkouts, disconnected, linked_worktree,
    never_linked,
};
pub(crate) use safety::untouched_clone;

/// Inspect only a checkout listed by an owning main repository in the scan scope.
pub(crate) fn inspect_registered(
    root: &Path,
    owner: &Path,
    registration: &Registration,
    cutoff: Cutoff,
) -> Result<Inspection> {
    use Inspection::{Eligible, Protected, Retained};
    let path = registration.path.as_path();
    if path == owner || owner.starts_with(path) || root.starts_with(path) {
        return Ok(Retained);
    }
    if !is_canonical(path).unwrap_or(false) || check_scan_root(path).is_err() {
        return Ok(Retained);
    }
    if !check_root_boundary(path)? {
        return Ok(Protected(Protection::FilesystemBoundary));
    }
    if contains_working_directory(path)? {
        return Ok(Protected(Protection::WorkingDirectory));
    }
    if kept_by_ancestor(path)? || kept_by_ancestor(owner)? {
        return Ok(Protected(Protection::KeepMarker));
    }
    if cutoff.is_recent(fs::metadata(path)?.modified()?) {
        return Ok(Protected(Protection::RecentlyModified));
    }
    for ancestor in path.ancestors().skip(1) {
        if opaque_checkout(ancestor)? {
            return Ok(Protected(Protection::VersionControlMetadata));
        }
    }
    // Measure Git metadata too: worktree remove deletes this registration.
    let Some(candidate) = registration::inspect(owner, registration)? else {
        return Ok(Retained);
    };
    if kept_by_ancestor(&candidate.git_dir)? {
        return Ok(Protected(Protection::KeepMarker));
    }
    for dir in candidate
        .git_dir
        .ancestors()
        .take_while(|dir| *dir != owner)
    {
        if !check_root_boundary(dir)? {
            return Ok(Protected(Protection::FilesystemBoundary));
        }
    }
    if cutoff.is_recent(activity_time(&candidate)?) {
        return Ok(Protected(Protection::RecentlyModified));
    }
    // A broken enclosing repository is not permission to remove the worktree.
    if !crate::vcs::untracked_in_ancestors(path).unwrap_or(false) {
        return Ok(Protected(Protection::VersionControlMetadata));
    }
    if let Measurement::Protected(reason) = tree::tree_size(&candidate.git_dir, TreeKind::Contents)?
    {
        return Ok(Protected(reason));
    }
    // Most checkouts in use are dirty; reject them before measuring the tree.
    if !safety::is_safe(&candidate)? {
        return Ok(Protected(Protection::ChangedWorktree));
    }
    let bytes = match tree::tree_size(path, TreeKind::LinkedCheckoutRoot)? {
        Measurement::Protected(reason) => return Ok(Protected(reason)),
        Measurement::Bytes(size) if cutoff.is_recent(size.newest) => {
            return Ok(Protected(Protection::RecentlyModified));
        }
        Measurement::Bytes(size) => size.bytes,
    };
    Ok(Eligible(Measured { candidate, bytes }))
}

impl Measured {
    pub(crate) fn owner(&self) -> &Path {
        &self.candidate.owner
    }

    pub(crate) fn path(&self) -> &Path {
        &self.candidate.checkout
    }

    pub(crate) fn branch(&self) -> &str {
        &self.candidate.branch
    }

    /// The commit that the branch is at.
    pub(crate) fn commit(&self) -> Option<&str> {
        std::str::from_utf8(&self.candidate.head).ok()
    }

    /// Revalidate both eligibility and the age cutoff just before invoking Git.
    pub(crate) fn remove(&self, root: &Path, cutoff: Cutoff) -> Result<()> {
        let current = match fresh_registration(self.owner(), self.path())? {
            Some(registration) => inspect_registered(root, self.owner(), &registration, cutoff)?,
            None => Inspection::Retained,
        };
        if !matches!(current, Inspection::Eligible(ref candidate) if candidate == self)
            || cutoff.is_recent(activity_time(&self.candidate)?)
        {
            return Err(format!(
                "Git worktree changed or is no longer safe to remove: {:?}",
                self.path()
            )
            .into());
        }
        git_remove(&self.candidate)
    }
}

/// Re-lists the owner's checkouts and returns the one at `path`, if still registered.
fn fresh_registration(owner: &Path, path: &Path) -> Result<Option<Registration>> {
    if !git_marker(owner)?.is_some_and(|marker| marker.is_dir()) {
        return Ok(None);
    }
    Ok(checkouts(owner)?.and_then(|checkouts| {
        checkouts
            .into_iter()
            .find_map(|(listed, registration)| registration.filter(|_| listed == path))
    }))
}

/// Asks Git to remove the checkout; Git refuses if it became dirty meanwhile.
fn git_remove(expected: &Candidate) -> Result<()> {
    // Without a time limit: this deletes the checkout.
    let mut command = git_command(&expected.owner, &["worktree", "remove", "--"]);
    let command = command.arg(&expected.checkout).stdin(Stdio::null());
    let command = command.stdout(Stdio::null()).stderr(Stdio::piped());
    let output = spawn(command)?.wait_with_output()?;
    if !output.status.success() {
        return Err(format!(
            "git worktree remove failed at {:?}: {:?}",
            expected.checkout,
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    Ok(())
}

/// Git has no dependable last-use timestamp; take the newest available mtime
/// so recent checkout, index, HEAD, reflog, or branch activity keeps the tree.
fn activity_time(candidate: &Candidate) -> std::io::Result<SystemTime> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let mut newest = fs::metadata(&candidate.checkout)?.modified()?;
    let common = candidate.owner.join(".git");
    let paths = [
        candidate.checkout.join(".git"),
        candidate.git_dir.clone(),
        candidate.git_dir.join("index"),
        candidate.git_dir.join("HEAD"),
        candidate.git_dir.join("logs/HEAD"),
        common.join("refs/heads").join(&candidate.branch),
        common.join("logs/refs/heads").join(&candidate.branch),
    ];
    for path in paths {
        match fs::metadata(path) {
            Ok(metadata) => newest = newest.max(metadata.modified()?),
            // With reftable, `refs/heads` is a file.
            Err(err) if matches!(err.kind(), NotFound | NotADirectory) => (),
            Err(err) => return Err(err),
        }
    }
    Ok(newest)
}
