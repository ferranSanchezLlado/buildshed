//! Verify linked-checkout registration and cleanliness before asking Git to
//! remove the checkout without `--force`. The branch stays in the owner repository.

mod registration;
mod safety;
#[cfg(test)]
mod tests;

use crate::{
    Result,
    fs::{Identity, check_root_boundary, contains_working_directory, is_canonical},
    protection::{Protection, check_scan_root, kept_by_ancestor},
    tree::{self, Measurement, TreeKind},
    vcs::git,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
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
    identity: Identity,
    git_identity: Identity,
}

/// A Git-managed deletion and its measured size.
#[derive(Debug, PartialEq)]
pub(crate) struct Measured {
    candidate: Candidate,
    pub(crate) bytes: u64,
}

#[derive(PartialEq)]
pub(crate) struct LinkedRoot {
    pub(crate) owner: PathBuf,
    identity: Identity,
    git_identity: Identity,
}

pub(crate) enum Inspection {
    Eligible(Measured),
    Protected(Protection),
    Retained,
}

/// A non-directory `.git` marker may be a linked worktree, submodule, or
/// malformed repository. None is a safe place for independent cleanup.
pub(crate) fn opaque_checkout(path: &Path) -> io::Result<bool> {
    Ok(git_marker(path)?.is_some_and(|marker| !marker.is_dir()))
}

fn git_marker(path: &Path) -> io::Result<Option<fs::FileType>> {
    match path.join(".git").symlink_metadata() {
        Ok(metadata) => Ok(Some(metadata.file_type())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) use registration::{Registration, checkouts, linked_root};

pub(crate) fn cutoff(days: u64) -> SystemTime {
    SystemTime::now()
        .checked_sub(Duration::from_secs(days.saturating_mul(86400)))
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Inspect only a checkout listed by an owning main repository in the scan scope.
pub(crate) fn inspect_registered(
    root: &Path,
    owner: &Path,
    registration: &Registration,
    cutoff: SystemTime,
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
    if fs::metadata(path)?.modified()? > cutoff {
        return Ok(Retained);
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
    if activity_time(&candidate)? > cutoff {
        return Ok(Retained);
    }
    let parent = path.parent().ok_or("missing checkout parent")?;
    // A broken enclosing repository is not permission to remove the worktree.
    if !crate::vcs::untracked_in_ancestors(parent, path).unwrap_or(false) {
        return Ok(Protected(Protection::VersionControlMetadata));
    }
    if let Measurement::Protected(reason) = tree::tree_size(&candidate.git_dir, TreeKind::Contents)?
    {
        return Ok(Protected(reason));
    }
    let bytes = match tree::tree_size(path, TreeKind::LinkedCheckoutRoot)? {
        Measurement::Protected(reason) => return Ok(Protected(reason)),
        Measurement::Bytes(bytes) => bytes,
    };
    if !safety::is_safe(&candidate)? {
        return Ok(Retained);
    }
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

    /// Revalidate both eligibility and the age cutoff just before invoking Git.
    pub(crate) fn remove(&self, root: &Path, cutoff: SystemTime) -> Result<()> {
        let current = match fresh_registration(self.owner(), self.path())? {
            Some(registration) => inspect_registered(root, self.owner(), &registration, cutoff)?,
            None => Inspection::Retained,
        };
        if !matches!(current, Inspection::Eligible(ref candidate) if candidate == self)
            || activity_time(&self.candidate)? > cutoff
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

fn fresh_registration(owner: &Path, path: &Path) -> Result<Option<Registration>> {
    if !git_marker(owner)?.is_some_and(|marker| marker.is_dir()) {
        return Ok(None);
    }
    Ok(checkouts(owner)?.and_then(|checkouts| {
        checkouts
            .into_iter()
            .find(|registration| registration.path == path)
    }))
}

/// Inspect `checkout` and return it only when its registration and contents are safe.
#[cfg(test)]
pub(crate) fn inspect(root: &Path, checkout: &Path) -> Result<Option<Candidate>> {
    let root = root.canonicalize()?;
    let checkout = checkout.canonicalize()?;
    let Some(LinkedRoot { owner, .. }) = linked_root(&checkout)? else {
        return Ok(None);
    };
    if !owner.starts_with(&root) || checkout == root {
        return Ok(None);
    }
    let Some(registration) = fresh_registration(&owner, &checkout)? else {
        return Ok(None);
    };
    let Some(candidate) = registration::inspect(&owner, &registration)? else {
        return Ok(None);
    };
    Ok(safety::is_safe(&candidate)?.then_some(candidate))
}

/// Revalidate `expected` and ask Git to remove the checkout without force.
#[cfg(test)]
pub(crate) fn remove(root: &Path, checkout: &Path, expected: &Candidate) -> Result<()> {
    let Some(registration) = fresh_registration(&expected.owner, &checkout.canonicalize()?)? else {
        return Err(format!("Git worktree is no longer registered: {checkout:?}").into());
    };
    let current = inspect_registered(
        &root.canonicalize()?,
        &expected.owner,
        &registration,
        cutoff(0),
    )?;
    if !matches!(current, Inspection::Eligible(ref measured) if &measured.candidate == expected) {
        return Err(
            format!("Git worktree changed or is no longer safe to remove: {checkout:?}").into(),
        );
    }
    git_remove(expected)
}

fn git_remove(expected: &Candidate) -> Result<()> {
    let output = git(
        &expected.owner,
        &["worktree", "remove", "--"],
        Some(expected.checkout.as_os_str()),
    )?;
    if !output.status.success() {
        return Err(format!(
            "git worktree remove failed at {:?}: {}",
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
