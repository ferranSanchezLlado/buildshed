//! Verifies that a checkout path corresponds to the expected linked-worktree registration.

use super::{Candidate, git_outputs};
use crate::{Result, vcs::git};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

struct ListedCheckout {
    owner: PathBuf,
    branch: String,
    head: Vec<u8>,
}

/// Resolve a checkout's Git registration and return it if it belongs beneath `root`.
pub(super) fn inspect(root: &Path, checkout: &Path) -> Result<Option<Candidate>> {
    let root = root.canonicalize()?;
    let checkout = checkout.canonicalize()?;
    if checkout == root || !has_pointer(&checkout)? {
        return Ok(None);
    }

    let list = git(&checkout, &["worktree", "list", "--porcelain", "-z"], None)?;
    if !list.status.success() {
        return Ok(None);
    }
    let Some(ListedCheckout {
        owner,
        branch,
        head,
    }) = listed_checkout(&list.stdout, &checkout)
    else {
        return Ok(None);
    };
    let Some(git_dir) = linked_git_dir(&root, &checkout, &owner)? else {
        return Ok(None);
    };
    if !branch_matches_head(&checkout, &branch, &head)? {
        return Ok(None);
    }
    Ok(Some(Candidate {
        branch,
        head,
        identity: super::tree::Identity::from_metadata(&fs::metadata(&checkout)?),
        checkout,
        owner,
        git_dir,
    }))
}

/// Check whether `.git` is a regular-file pointer used by linked worktrees.
fn has_pointer(checkout: &Path) -> Result<bool> {
    match checkout.join(".git").symlink_metadata() {
        Ok(metadata) => Ok(metadata.is_file()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Find the matching non-bare, unlocked checkout record in Git's porcelain listing.
fn listed_checkout(list: &[u8], checkout: &Path) -> Option<ListedCheckout> {
    let mut fields = list.split(|&byte| byte == 0);
    let owner = listed_path(fields.next()?)?;
    if owner == checkout
        || fields
            .by_ref()
            .take_while(|field| !field.is_empty())
            .any(|field| field == b"bare")
    {
        return None;
    }

    while let Some(path) = fields.next() {
        let mut record = fields.by_ref().take_while(|field| !field.is_empty());
        if listed_path(path).as_deref() != Some(checkout) {
            record.for_each(drop);
            continue;
        }

        let head = record.next()?.strip_prefix(b"HEAD ")?.into();
        let branch = record.next()?.strip_prefix(b"branch refs/heads/")?;
        // Detached, locked, and prunable records cannot have exactly these fields.
        if record.next().is_some() {
            return None;
        }
        return Some(ListedCheckout {
            owner,
            branch: std::str::from_utf8(branch).ok()?.into(),
            head,
        });
    }
    None
}

/// Parse a `worktree ` record field as a canonical absolute path.
fn listed_path(field: &[u8]) -> Option<PathBuf> {
    canonical_absolute_path(field.strip_prefix(b"worktree ")?)
}

/// Verify that Git's physical metadata paths agree and remain under the scan root.
fn linked_git_dir(root: &Path, checkout: &Path, owner: &Path) -> Result<Option<PathBuf>> {
    if !owner.starts_with(root) {
        return Ok(None);
    }
    let Some([common, checkout_top, git_dir]) = physical_git_paths(
        checkout,
        ["--git-common-dir", "--show-toplevel", "--absolute-git-dir"],
    )?
    else {
        return Ok(None);
    };
    // Removal writes to the common administration directory. Both the owner
    // and the physical metadata must be covered by the scan root.
    if !common.starts_with(root) || checkout_top != checkout {
        return Ok(None);
    }
    let Some([owner_top, owner_git_dir]) =
        physical_git_paths(owner, ["--show-toplevel", "--absolute-git-dir"])?
    else {
        return Ok(None);
    };
    if owner_top != owner
        || owner_git_dir != common
        || git_dir.parent() != Some(common.join("worktrees").as_path())
        || !points_back(&git_dir, checkout)?
    {
        return Ok(None);
    }
    Ok(Some(git_dir))
}

/// Confirm the per-worktree metadata points back to this checkout's `.git` file.
fn points_back(git_dir: &Path, checkout: &Path) -> Result<bool> {
    // A pointer to another checkout's administration is invalid even if that
    // checkout has the same branch and HEAD.
    let backlink = match fs::read(git_dir.join("gitdir")) {
        Ok(backlink) => backlink,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let marker = checkout.join(".git");
    Ok(git_path(backlink.strip_suffix(b"\n").unwrap_or(&backlink))
        .and_then(|path| git_dir.join(path).canonicalize().ok())
        .as_deref()
        == Some(&marker))
}

/// Confirm `HEAD` is attached to `branch` and both resolve to the registered commit.
fn branch_matches_head(checkout: &Path, branch: &str, head: &[u8]) -> Result<bool> {
    let reference = format!("refs/heads/{branch}");
    // Both names must resolve, in order, to the commit in the registration.
    let oid_lines = [head, b"\n", head, b"\n"].concat();
    Ok(git_outputs(
        checkout,
        &["symbolic-ref", "--quiet", "HEAD"],
        format!("{reference}\n").as_bytes(),
    )? && git_outputs(
        checkout,
        &[
            "rev-parse",
            "--revs-only",
            "--end-of-options",
            "HEAD^{commit}",
            &reference,
        ],
        &oid_lines,
    )?)
}

/// Query Git for canonical absolute metadata paths, handling embedded newlines.
fn physical_git_paths<const N: usize>(
    checkout: &Path,
    options: [&str; N],
) -> Result<Option<[PathBuf; N]>> {
    let mut args = vec!["rev-parse", "--path-format=absolute"];
    args.extend(options);
    let result = git(checkout, &args, None)?;
    if !result.status.success() {
        return Ok(None);
    }
    let Some(bytes) = result.stdout.strip_suffix(b"\n") else {
        return Ok(None);
    };
    let lines: Vec<_> = bytes.split(|&b| b == b'\n').collect();
    let paths = if lines.len() == N {
        lines
            .into_iter()
            .map(canonical_absolute_path)
            .collect::<Option<Vec<_>>>()
    } else {
        // rev-parse has no NUL delimiter. Ask individually for paths containing newlines.
        let mut paths = Vec::new();
        for option in options {
            let result = git(
                checkout,
                &["rev-parse", "--path-format=absolute", option],
                None,
            )?;
            let path = result
                .stdout
                .strip_suffix(b"\n")
                .and_then(canonical_absolute_path);
            let Some(path) = path.filter(|_| result.status.success()) else {
                return Ok(None);
            };
            paths.push(path);
        }
        Some(paths)
    };
    Ok(paths.and_then(|paths| paths.try_into().ok()))
}

/// Convert bytes to a canonical absolute path, rejecting invalid or missing paths.
fn canonical_absolute_path(bytes: &[u8]) -> Option<PathBuf> {
    let path = git_path(bytes)?;
    if !path.is_absolute() {
        return None;
    }
    path.canonicalize().ok()
}

/// Interpret Git path bytes using the platform's native path encoding.
pub(super) fn git_path(bytes: &[u8]) -> Option<&Path> {
    #[cfg(unix)]
    {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        Some(Path::new(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(bytes).ok().map(Path::new)
    }
}
