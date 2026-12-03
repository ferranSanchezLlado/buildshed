//! Tree inspection, protection checks, and safe candidate-route validation.

use crate::protection::Protection;
use crate::{
    Result,
    boundary::{EntryKind, EntryMetadata},
    file_io::present,
    relative_path::RelativePath,
    rules,
    vcs::OTHER_VCS,
};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Marker name that protects a directory and its descendants from cleanup.
pub(crate) const KEEP_MARKER: &str = ".purgokeep";

/// Reports whether `path` or any ancestor contains the keep marker.
pub(crate) fn kept_by_ancestor(path: &Path) -> io::Result<bool> {
    for ancestor in path.ancestors() {
        if present(&ancestor.join(KEEP_MARKER))? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Debug, PartialEq)]
/// Platform-specific identity captured from filesystem metadata.
pub(crate) struct Identity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    created: Option<SystemTime>,
}

impl Identity {
    /// Captures the available stable identity fields from metadata.
    pub(crate) fn from_metadata(metadata: &fs::Metadata) -> Self {
        Self {
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            created: metadata.created().ok(),
        }
    }
}

/// Returns whether a name identifies version-control administrative metadata.
pub(crate) fn metadata_name(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case(".git")
        || OTHER_VCS
            .iter()
            .any(|marker| name.eq_ignore_ascii_case(marker))
}

/// Compare physical paths: the candidate or working directory may have been
/// reached through a symlink, or have a Windows extended-length prefix.
pub(crate) fn contains_working_directory(dir: &Path) -> io::Result<bool> {
    let cwd = std::env::current_dir()?.canonicalize()?;
    Ok(cwd.starts_with(dir.canonicalize()?))
}

/// Reports whether `dir` contains Git administrative data.
pub(crate) fn administrative_dir(dir: &Path) -> io::Result<bool> {
    Ok(administrative_reason(dir)?.is_some())
}

/// Returns the protection reason for recognized Git metadata.
fn administrative_reason(dir: &Path) -> io::Result<Option<Protection>> {
    if present(&dir.join("HEAD"))?
        && present(&dir.join("objects"))?
        && (present(&dir.join("refs"))? || present(&dir.join("reftable"))?)
    {
        return Ok(Some(Protection::GitAdministrativeDirectory));
    }
    Ok(None)
}

/// Selects how a tree is interpreted during sizing and protection checks.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum TreeKind {
    /// A build output; project manifests are protected.
    BuildOutput,
    /// Ordinary directory contents.
    Contents,
    /// A linked checkout root whose `.git` entry is treated specially.
    LinkedCheckoutRoot,
}

#[derive(Debug, PartialEq)]
/// Result of measuring a tree, or the reason measurement is refused.
pub(crate) enum Measurement {
    Bytes(u64),
    Protected(Protection),
}

use Measurement::{Bytes, Protected};

/// Measures a directory tree, returning its size or its protection reason.
pub(crate) fn tree_size(dir: &Path, kind: TreeKind) -> io::Result<Measurement> {
    let metadata = EntryMetadata::read(dir)?;
    if !matches!(metadata.kind, EntryKind::Directory) {
        return Ok(Protected(Protection::NotDirectory));
    }
    directory_size(dir, &metadata, kind, true)
}

/// Check the checkout root itself against its containing directory's device.
pub(crate) fn check_root_boundary(dir: &Path) -> io::Result<bool> {
    let Some(parent) = dir.parent() else {
        return Ok(false);
    };
    let parent = EntryMetadata::read(parent)?;
    let root = EntryMetadata::read(dir)?;
    Ok(matches!(root.kind, EntryKind::Directory) && !root.crosses_from(&parent)?)
}

/// Measures a directory's entries, optionally splitting work into batches.
fn directory_size(
    dir: &Path,
    metadata: &EntryMetadata,
    kind: TreeKind,
    may_split: bool,
) -> io::Result<Measurement> {
    if let Some(reason) = administrative_reason(dir)? {
        return Ok(Protected(reason));
    }
    let mut entries = fs::read_dir(dir)?;
    // Narrow directories can lead to wide build trees. Once a batch splits,
    // each worker streams its whole subtree without starting more workers.
    if !may_split {
        return entry_sizes(entries, metadata, kind, false);
    }
    const BATCH: usize = 512;
    const PARALLEL_THRESHOLD: usize = 48;
    let mut batch = Vec::new();
    let mut total = 0u64;
    loop {
        for entry in entries.by_ref().take(BATCH) {
            batch.push(entry?);
        }
        let result = if batch.len() < PARALLEL_THRESHOLD {
            entry_sizes(batch.iter().map(Ok), metadata, kind, true)?
        } else {
            parallel_sizes(&batch, metadata, kind)?
        };
        let Bytes(bytes) = result else {
            return Ok(result);
        };
        total = add_bytes(total, bytes)?;
        if batch.len() < BATCH {
            return Ok(Bytes(total));
        }
        batch.clear();
    }
}

/// Measures a batch using a bounded number of scoped worker threads.
fn parallel_sizes(
    entries: &[fs::DirEntry],
    parent: &EntryMetadata,
    kind: TreeKind,
) -> io::Result<Measurement> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    std::thread::scope(|scope| {
        let mut chunks = entries.chunks(entries.len().div_ceil(workers));
        let first = chunks.next().expect("nonempty parallel batch");
        let handles = chunks
            .map(|chunk| {
                std::thread::Builder::new().spawn_scoped(scope, move || {
                    entry_sizes(chunk.iter().map(Ok), parent, kind, false)
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        let first = entry_sizes(first.iter().map(Ok), parent, kind, false)?;
        let Bytes(mut sum) = first else {
            return Ok(first);
        };
        for handle in handles {
            let result = handle
                .join()
                .map_err(|_| io::Error::other("size worker panicked"))??;
            let Bytes(bytes) = result else {
                return Ok(result);
            };
            sum = add_bytes(sum, bytes)?;
        }
        Ok(Bytes(sum))
    })
}

/// Adds byte counts, reporting overflow as an I/O error.
fn add_bytes(a: u64, b: u64) -> io::Result<u64> {
    a.checked_add(b)
        .ok_or_else(|| io::Error::other("output size exceeds u64"))
}

/// CMake writes its own Makefiles into the build tree. They do not mark a nested source project.
fn generated_makefile(path: &Path) -> bool {
    use std::io::Read;
    if path.file_name().is_none_or(|name| name != "Makefile") {
        return false;
    }
    let mut header = [0; b"# CMAKE generated file: DO NOT EDIT!".len()];
    crate::file_io::open_regular(path).is_ok_and(|mut file| {
        file.read_exact(&mut header).is_ok() && &header == b"# CMAKE generated file: DO NOT EDIT!"
    })
}

/// Measures entries and stops at the first protected or invalid entry.
fn entry_sizes<E: std::borrow::Borrow<fs::DirEntry>>(
    entries: impl IntoIterator<Item = io::Result<E>>,
    parent: &EntryMetadata,
    kind: TreeKind,
    may_split: bool,
) -> io::Result<Measurement> {
    let nested_kind = if kind == TreeKind::LinkedCheckoutRoot {
        TreeKind::Contents
    } else {
        kind
    };
    let mut size = 0_u64;
    for entry in entries {
        let entry = entry?;
        let entry = entry.borrow();
        let name = entry.file_name();
        if name == KEEP_MARKER {
            return Ok(Protected(Protection::KeepMarker));
        }
        let worktree_pointer = kind == TreeKind::LinkedCheckoutRoot && name == ".git";
        if !worktree_pointer && metadata_name(&name) {
            return Ok(Protected(Protection::VersionControlMetadata));
        }
        if kind == TreeKind::BuildOutput
            && rules::is_project_manifest(&name)
            && !generated_makefile(&entry.path())
        {
            return Ok(Protected(Protection::ProjectManifest));
        }
        let path = entry.path();
        let metadata = EntryMetadata::read(&path)?;
        if metadata.crosses_from(parent)? {
            return Ok(Protected(Protection::FilesystemBoundary));
        }
        let bytes = match metadata.kind {
            EntryKind::File(bytes) => bytes,
            EntryKind::Directory if !worktree_pointer => {
                let result = directory_size(&path, &metadata, nested_kind, may_split)?;
                let Bytes(bytes) = result else {
                    return Ok(result);
                };
                bytes
            }
            EntryKind::Symlink if !worktree_pointer => 0,
            _ if worktree_pointer => return Ok(Protected(Protection::InvalidWorktreePointer)),
            _ => return Ok(Protected(Protection::SpecialEntry)),
        };
        size = add_bytes(size, bytes)?;
    }
    Ok(Bytes(size))
}

/// Rejects scan roots located inside repository metadata.
pub(crate) fn check_scan_root(root: &Path) -> Result<()> {
    for ancestor in root.ancestors() {
        if ancestor.file_name().is_some_and(metadata_name)
            || (ancestor != root && administrative_dir(ancestor)?)
        {
            return Err(
                format!("refusing to scan inside repository metadata: {ancestor:?}").into(),
            );
        }
    }
    Ok(())
}

/// Validates each directory edge in a candidate route and returns its path.
pub(crate) fn validate_route(
    root: &Path,
    relative: &RelativePath,
    blocks_descendants: impl FnMut(&Path) -> Result<bool>,
) -> Result<PathBuf> {
    checked_route(root, relative, false, blocks_descendants)
}

/// Rewalk the route to a regular file, including its final mount-boundary check.
pub(crate) fn validate_file_route(
    root: &Path,
    relative: &RelativePath,
    blocks_descendants: impl FnMut(&Path) -> Result<bool>,
) -> Result<PathBuf> {
    checked_route(root, relative, true, blocks_descendants)
}

/// Reject changed path components; only the final entry may be a regular file.
fn checked_route(
    root: &Path,
    relative: &RelativePath,
    file: bool,
    mut blocks_descendants: impl FnMut(&Path) -> Result<bool>,
) -> Result<PathBuf> {
    let mut parent = EntryMetadata::read(root)?;
    if !matches!(parent.kind, EntryKind::Directory)
        || root.canonicalize()?.as_os_str() != root.as_os_str()
    {
        return Err(format!("scan root changed or is not canonical: {root:?}").into());
    }
    check_scan_root(root)?;

    let relative = relative.as_path();
    let path = root.join(relative);
    let mut current = root.to_owned();
    for name in relative {
        let child = current.join(name);
        if metadata_name(name) || administrative_dir(&current)? {
            return Err(format!("candidate path is protected or changed: {child:?}").into());
        }
        let metadata = EntryMetadata::read(&child)?;
        let expected_kind = if file && child == path {
            matches!(metadata.kind, EntryKind::File(_))
        } else {
            matches!(metadata.kind, EntryKind::Directory)
        };
        if !expected_kind || metadata.crosses_from(&parent)? {
            return Err(format!("candidate path is protected or changed: {child:?}").into());
        }
        if child != path && blocks_descendants(&child)? {
            return Err(format!("candidate is inside a recognized output: {child:?}").into());
        }
        current = child;
        parent = metadata;
    }
    if path.canonicalize()?.as_os_str() != path.as_os_str() {
        return Err(format!("candidate directory changed: {path:?}").into());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_output_requires_all_batches_to_pass_protection_checks() {
        let temp = tempfile::tempdir().unwrap();
        // Cargo-like layout: the root is narrow; the wide directory is deeper.
        let wide = temp.path().join("debug/deps");
        fs::create_dir_all(&wide).unwrap();
        for i in 0..530 {
            fs::write(wide.join(i.to_string()), [1]).unwrap();
        }
        assert_eq!(
            tree_size(temp.path(), TreeKind::Contents).unwrap(),
            Bytes(530)
        );
        let nested = wide.join("nested");
        fs::create_dir_all(nested.join(".git")).unwrap();
        assert_eq!(
            tree_size(temp.path(), TreeKind::Contents).unwrap(),
            Protected(Protection::VersionControlMetadata)
        );
    }

    #[test]
    fn nested_keep_marker_matches_exact_name_for_all_tree_kinds() {
        let temp = tempfile::tempdir().unwrap();
        let nested = temp.path().join("nested");
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join(".PURGOKEEP"), [1]).unwrap();
        assert_eq!(
            tree_size(temp.path(), TreeKind::Contents).unwrap(),
            Bytes(1)
        );
        fs::remove_file(nested.join(".PURGOKEEP")).unwrap();
        fs::create_dir(nested.join(KEEP_MARKER)).unwrap();
        for kind in [
            TreeKind::Contents,
            TreeKind::BuildOutput,
            TreeKind::LinkedCheckoutRoot,
        ] {
            assert_eq!(
                tree_size(temp.path(), kind).unwrap(),
                Protected(Protection::KeepMarker)
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn dangling_keep_marker_symlink_protects_tree() {
        let temp = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("missing", temp.path().join(KEEP_MARKER)).unwrap();
        assert_eq!(
            tree_size(temp.path(), TreeKind::Contents).unwrap(),
            Protected(Protection::KeepMarker)
        );
    }
}
