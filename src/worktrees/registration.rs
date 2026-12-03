//! Verifies that a checkout path corresponds to the expected linked-worktree registration.

use super::{Candidate, LinkedRoot, git_marker, git_outputs};
use crate::{Result, vcs::git};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) struct Registration {
    pub(crate) path: PathBuf,
    branch: String,
    head: Vec<u8>,
}

/// Verify that the listed checkout, branch, and paths agree with Git's actual metadata.
pub(super) fn inspect(owner: &Path, registration: &Registration) -> Result<Option<Candidate>> {
    let Registration {
        path: checkout,
        branch,
        head,
    } = registration;
    if checkout == owner || !has_pointer(checkout)? {
        return Ok(None);
    }
    let Some(git_dir) = linked_git_dir(checkout, owner)? else {
        return Ok(None);
    };
    if !branch_matches_head(checkout, branch, head)? {
        return Ok(None);
    }
    Ok(Some(Candidate {
        branch: branch.clone(),
        head: head.clone(),
        identity: super::tree::Identity::from_metadata(&fs::metadata(checkout)?),
        checkout: checkout.clone(),
        owner: owner.to_owned(),
        git_identity: super::tree::Identity::from_metadata(&fs::metadata(&git_dir)?),
        git_dir,
    }))
}

/// Check whether `.git` is a regular-file pointer used by linked worktrees.
fn has_pointer(checkout: &Path) -> Result<bool> {
    Ok(git_marker(checkout)?.is_some_and(|marker| marker.is_file()))
}

/// Parse ordinary, unlocked, attached checkout records.
fn parse_checkout<'a>(mut record: impl Iterator<Item = &'a [u8]>) -> Option<Registration> {
    let path = listed_path(record.next()?)?;
    let head = record.next()?.strip_prefix(b"HEAD ")?.into();
    let branch = record.next()?.strip_prefix(b"branch refs/heads/")?;
    if record.next().is_some() {
        return None;
    }
    Some(Registration {
        path,
        branch: std::str::from_utf8(branch).ok()?.into(),
        head,
    })
}

/// List existing linked checkouts of a verified main repository.
pub(crate) fn checkouts(owner: &Path) -> Result<Option<Vec<Registration>>> {
    let list = git(owner, &["worktree", "list", "--porcelain", "-z"], None)?;
    if !list.status.success() {
        return Ok(None);
    }
    let mut records = records(&list.stdout);
    let Some(mut main) = records.next() else {
        return Ok(None);
    };
    if main.next().and_then(listed_path).as_deref() != Some(owner)
        || main.any(|field| field == b"bare")
    {
        return Ok(None);
    }
    Ok(Some(records.filter_map(parse_checkout).collect()))
}

/// Verify an explicitly named linked root, including locked or detached roots.
pub(crate) fn linked_root(path: &Path) -> Result<Option<LinkedRoot>> {
    if !has_pointer(path)? {
        return Ok(None);
    }
    let list = git(path, &["worktree", "list", "--porcelain", "-z"], None)?;
    if !list.status.success() {
        return Ok(None);
    }
    let mut records = records(&list.stdout);
    let Some(mut main) = records.next() else {
        return Ok(None);
    };
    let Some(owner) = main.next().and_then(listed_path) else {
        return Ok(None);
    };
    if owner == path
        || main.any(|field| field == b"bare")
        || !records.any(|mut record| record.next().and_then(listed_path).as_deref() == Some(path))
    {
        return Ok(None);
    }
    let Some(git_dir) = linked_git_dir(path, &owner)? else {
        return Ok(None);
    };
    Ok(Some(LinkedRoot {
        owner,
        identity: super::tree::Identity::from_metadata(&fs::metadata(path)?),
        git_identity: super::tree::Identity::from_metadata(&fs::metadata(git_dir)?),
    }))
}

/// Porcelain separates NUL-delimited records with an additional NUL.
fn records(mut list: &[u8]) -> impl Iterator<Item = impl Iterator<Item = &[u8]>> {
    std::iter::from_fn(move || {
        let end = list.windows(2).position(|pair| pair == b"\0\0")?;
        let record = &list[..end];
        list = &list[end + 2..];
        Some(record.split(|byte| *byte == 0))
    })
}

/// Parse a `worktree ` record field as a canonical absolute path.
fn listed_path(field: &[u8]) -> Option<PathBuf> {
    canonical_absolute_path(field.strip_prefix(b"worktree ")?)
}

/// Verify that Git's physical metadata paths agree and remain under the owner.
fn linked_git_dir(checkout: &Path, owner: &Path) -> Result<Option<PathBuf>> {
    let Some([common, checkout_top, git_dir]) = physical_git_paths(
        checkout,
        ["--git-common-dir", "--show-toplevel", "--absolute-git-dir"],
    )?
    else {
        return Ok(None);
    };
    // Removal writes to the common administration directory. Both the owner
    // and the physical metadata must be covered by the scan root.
    if common != owner.join(".git") || checkout_top != checkout {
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
