//! Verifies that a checkout path corresponds to the expected linked-worktree registration.

use super::{Candidate, CheckoutRoot, LinkedWorktree};
use crate::{
    Result,
    fs::{present, read_regular},
    protection::administrative_dir,
    vcs::{canonical_absolute_path, git, git_marker, git_outputs, git_path},
};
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
        identity: super::Identity::from_metadata(&fs::metadata(checkout)?),
        checkout: checkout.clone(),
        owner: owner.to_owned(),
        git_identity: super::Identity::from_metadata(&fs::metadata(&git_dir)?),
        git_dir,
    }))
}

/// Check whether `.git` is a regular-file pointer used by linked worktrees.
fn has_pointer(checkout: &Path) -> Result<bool> {
    Ok(git_marker(checkout)?.is_some_and(|marker| marker.is_file()))
}

/// Parse the fields after `worktree` of an ordinary, unlocked, attached checkout record.
fn parse_checkout<'a>(
    path: &Path,
    mut fields: impl Iterator<Item = &'a [u8]>,
) -> Option<Registration> {
    let head = fields.next()?.strip_prefix(b"HEAD ")?.into();
    let branch = fields.next()?.strip_prefix(b"branch refs/heads/")?;
    if fields.next().is_some() {
        return None;
    }
    Some(Registration {
        path: path.to_owned(),
        branch: std::str::from_utf8(branch).ok()?.into(),
        head,
    })
}

/// A linked checkout listed by Git, with its registration when it is ordinary.
pub(crate) type Listed = (PathBuf, Option<Registration>);

/// Run `git worktree list` in `dir`; return the non-bare main worktree and linked records.
fn worktree_list(dir: &Path) -> Result<Option<(PathBuf, Vec<Listed>)>> {
    let list = git(dir, &["worktree", "list", "--porcelain", "-z"], None)?;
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
    if main.any(|field| field == b"bare") {
        return Ok(None);
    }
    let linked = records
        .filter_map(|mut record| {
            let path = record.next().and_then(listed_path)?;
            let registration = parse_checkout(&path, record);
            Some((path, registration))
        })
        .collect();
    Ok(Some((owner, linked)))
}

/// Whether `owner` looks like an ordinary repository without linked checkouts,
/// so that Git has none to list. This does not verify the repository: every
/// candidate in it still has Git do that before it becomes eligible.
pub(crate) fn never_linked(owner: &Path) -> io::Result<bool> {
    let git_dir = owner.join(".git");
    Ok(administrative_dir(&git_dir)?
        && !present(&git_dir.join("worktrees"))?
        // Its repository is elsewhere.
        && !present(&git_dir.join("commondir"))?)
}

/// List existing linked checkouts of a verified main repository.
pub(crate) fn checkouts(owner: &Path) -> Result<Option<Vec<Listed>>> {
    Ok(worktree_list(owner)?
        .filter(|(main, _)| main == owner)
        .map(|(_, linked)| linked))
}

/// The path in `file`, one of the two links between a repository and its worktree.
fn link(file: &Path, prefix: &[u8]) -> Option<PathBuf> {
    let text = read_regular(file, 64 << 10)?;
    let path = text.strip_prefix(prefix)?;
    let path = git_path(path.strip_suffix(b"\n").unwrap_or(path))?;
    Some(file.parent()?.join(path))
}

/// Whether the `.git` file of `checkout` names a registration of `owner`. Without
/// asking Git, so this is no permission to change anything.
pub(crate) fn belongs(owner: &Path, checkout: &Path) -> bool {
    let git_dir = link(&checkout.join(".git"), b"gitdir: ").and_then(|dir| dir.canonicalize().ok());
    git_dir.is_some_and(|dir| dir.parent() == Some(&owner.join(".git/worktrees")))
}

/// Whether `link` leads to `expected`, or nowhere; `None` if elsewhere, or if that
/// cannot be told.
fn leads(link: &Path, expected: &Path) -> Option<bool> {
    match link.canonicalize() {
        Ok(found) => (found == expected.canonicalize().ok()?).then_some(true),
        Err(error) => (error.kind() == io::ErrorKind::NotFound).then_some(false),
    }
}

/// Whether a link between `owner` and its worktree leads nowhere, as after a move, and
/// `git worktree repair` can mend it. `None` if one leads elsewhere, as in a copy to the
/// original, or cannot be followed.
pub(crate) fn disconnected(owner: &Path, checkout: &Path) -> Option<bool> {
    let marker = checkout.join(".git");
    if !present(&marker).ok()? {
        return Some(false);
    }
    let git_dir = link(&marker, b"gitdir: ")?;
    let registration = owner.join(".git/worktrees").join(git_dir.file_name()?);
    let there = leads(&git_dir, &registration)?;
    let back = registration.join("gitdir");
    if !present(&back).ok()? {
        return Some(false);
    }
    let back = leads(&link(&back, b"")?, &marker)?;
    Some(!there || !back)
}

/// Whether `git worktree repair` in `owner` takes over no worktree of another repository:
/// each registration leads to one that leads back, or a link between them leads nowhere.
pub(crate) fn can_repair(owner: &Path) -> bool {
    let own = |registration: &Path| {
        let marker = link(&registration.join("gitdir"), b"")?;
        if !present(&marker).ok()? {
            return Some(());
        }
        leads(&link(&marker, b"gitdir: ")?, registration).map(|_| ())
    };
    fs::read_dir(owner.join(".git/worktrees")).is_ok_and(|mut entries| {
        entries.all(|entry| entry.is_ok_and(|entry| own(&entry.path()).is_some()))
    })
}

/// Verify a scan root whose `.git` is a file: a linked worktree of a main
/// repository, or a checkout such as a submodule that owns its Git directory.
/// Either way Git must report the root itself as the top level.
pub(crate) fn checkout_root(path: &Path) -> Result<Option<CheckoutRoot>> {
    if !has_pointer(path)? {
        return Ok(None);
    }
    let git_dir = match linked_root(path)? {
        Some((_, git_dir)) => git_dir,
        None => match own_git_dir(path)? {
            Some(git_dir) => git_dir,
            None => return Ok(None),
        },
    };
    Ok(Some(identify(path, &git_dir)?))
}

fn identify(path: &Path, git_dir: &Path) -> Result<CheckoutRoot> {
    Ok(CheckoutRoot {
        identity: super::Identity::from_metadata(&fs::metadata(path)?),
        git_identity: super::Identity::from_metadata(&fs::metadata(git_dir)?),
    })
}

/// The linked worktree at `path`, unless it is locked. It may be dirty or detached.
pub(crate) fn linked_worktree(path: &Path) -> Result<Option<LinkedWorktree>> {
    if !has_pointer(path)? {
        return Ok(None);
    }
    let Some((owner, git_dir)) = linked_root(path)? else {
        return Ok(None);
    };
    if present(&git_dir.join("locked"))? {
        return Ok(None);
    }
    Ok(Some(LinkedWorktree {
        owner,
        checkout: identify(path, &git_dir)?,
    }))
}

/// The owner and git dir of a linked checkout, including locked or detached ones.
pub(super) fn linked_root(path: &Path) -> Result<Option<(PathBuf, PathBuf)>> {
    let Some((owner, linked)) = worktree_list(path)? else {
        return Ok(None);
    };
    if owner == path || !linked.iter().any(|(listed, _)| listed == path) {
        return Ok(None);
    }
    Ok(linked_git_dir(path, &owner)?.map(|git_dir| (owner, git_dir)))
}

/// The git dir of a checkout that is not a linked worktree, such as a
/// submodule. A copied pointer does not qualify: Git reports the original
/// checkout as top level, or the metadata belongs to a linked worktree.
fn own_git_dir(path: &Path) -> Result<Option<PathBuf>> {
    let Some([top, common, git_dir]) = physical_git_paths(
        path,
        ["--show-toplevel", "--git-common-dir", "--absolute-git-dir"],
    )?
    else {
        return Ok(None);
    };
    // Metadata inside the root would be walked as ordinary files.
    Ok((top == path && common == git_dir && !git_dir.starts_with(path)).then_some(git_dir))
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

/// Query Git for canonical absolute metadata paths. rev-parse has no NUL
/// delimiter, so a path containing a newline yields `None` and is retained.
pub(in crate::vcs) fn physical_git_paths<const N: usize>(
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
    let paths: Option<Vec<_>> = bytes
        .split(|&b| b == b'\n')
        .map(canonical_absolute_path)
        .collect();
    Ok(paths.and_then(|paths| paths.try_into().ok()))
}
