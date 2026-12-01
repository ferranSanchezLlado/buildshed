//! Verify linked-checkout registration and cleanliness before asking Git to
//! remove the checkout without `--force`. The branch stays in the owner repository.

/// Validates Git's registration for a linked checkout.
mod registration;
/// Checks whether removing a checkout would discard local state.
mod safety;
#[cfg(test)]
mod tests;

use crate::{
    Result,
    tree::{self, Measurement, TreeKind, contains_working_directory},
    vcs::git,
};
use std::path::{Path, PathBuf};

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

/// Check that a Git command succeeds and emits exactly the expected bytes.
fn git_outputs(checkout: &Path, args: &[&str], expected: &[u8]) -> Result<bool> {
    if expected.is_empty() {
        let (status, has_output) = crate::vcs::git_has_output(checkout, args, None)?;
        return Ok(status.success() && !has_output);
    }
    let output = git(checkout, args, None)?;
    Ok(output.status.success() && output.stdout == expected)
}
