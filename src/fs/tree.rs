//! Tree sizing that stops at the first protected entry. Sizing also records the
//! newest modification time, from the metadata it already reads.
//!
//! Every entry is checked before it counts, and the first protection ends the walk:
//!
//! ```text
//! entry ─▶ keep marker? ─▶ VCS metadata? ─▶ project manifest? ─▶ boundary or special?
//!              │                │           (build output only)          │
//!              └────────────────┴─────────────────┴──────────────────────┴─▶ Protected
//! ```
//!
//! An entry that cannot be read protects the tree as [`Protection::Unreadable`]:
//! a partially readable tree is never measured as complete.
//!
//! Each directory's names are read in full and the directory is closed before
//! any entry is measured, so open handles do not grow with depth. The names
//! are then measured in batches of 512. A batch of 48 or more is
//! shared among up to four scoped threads, each streaming its whole subtree
//! without splitting again; a smaller batch is measured inline and its
//! subdirectories may still split. Narrow roots thus reach wide build trees:
//!
//! ```text
//! target/ ─▶ debug/ ─▶ deps/ (530 entries)
//!                       ├─ batch 1 (512) ─▶ workers 1‥4, no further splitting
//!                       └─ batch 2 (18)  ─▶ inline
//! ```

use crate::{
    fs::{EntryKind, EntryMetadata, unreadable},
    protection::{KEEP_MARKER, Protection, administrative_dir, metadata_name},
    rules,
};
use std::{ffi::OsString, fs, io, path::Path, time::SystemTime};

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

/// Logical bytes in a tree and its newest modification time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Size {
    pub(crate) bytes: u64,
    /// The newest mtime of the tree root and every entry measured inside it.
    pub(crate) newest: SystemTime,
}

impl Size {
    /// Combines two measurements, reporting byte overflow as an I/O error.
    fn add(self, other: Self) -> io::Result<Self> {
        Ok(Self {
            bytes: self
                .bytes
                .checked_add(other.bytes)
                .ok_or_else(|| io::Error::other("output size exceeds u64"))?,
            newest: self.newest.max(other.newest),
        })
    }
}

/// Result of measuring a tree, or the reason measurement is refused.
#[derive(Debug, PartialEq)]
pub(crate) enum Measurement {
    Bytes(Size),
    Protected(Protection),
}

use Measurement::{Bytes, Protected};

/// Classify a failed read of `path`: an unreadable entry protects the tree;
/// any other error names the path.
fn read_error(path: &Path, error: io::Error) -> io::Result<Measurement> {
    if unreadable(&error) {
        return Ok(Protected(Protection::Unreadable));
    }
    Err(io::Error::new(error.kind(), format!("{path:?}: {error}")))
}

/// Measures a directory tree, returning its size or its protection reason.
pub(crate) fn tree_size(dir: &Path, kind: TreeKind) -> io::Result<Measurement> {
    let metadata = match EntryMetadata::read(dir) {
        Ok(metadata) => metadata,
        Err(error) => return read_error(dir, error),
    };
    if !matches!(metadata.kind, EntryKind::Directory) {
        return Ok(Protected(Protection::NotDirectory));
    }
    directory_size(dir, &metadata, kind, true)
}

/// The names in `dir`. Reading them in full closes the directory before
/// recursion; a `DirEntry` would keep it open on Unix.
fn read_names(dir: &Path) -> io::Result<Option<Vec<OsString>>> {
    if administrative_dir(dir)? {
        return Ok(None);
    }
    fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<_>>()
        .map(Some)
}

/// Measures a directory's entries, splitting them into parallel batches if allowed.
fn directory_size(
    dir: &Path,
    metadata: &EntryMetadata,
    kind: TreeKind,
    may_split: bool,
) -> io::Result<Measurement> {
    let names = match read_names(dir) {
        Ok(Some(names)) => names,
        Ok(None) => return Ok(Protected(Protection::GitAdministrativeDirectory)),
        Err(error) => return read_error(dir, error),
    };
    if !may_split {
        return entry_sizes(dir, &names, metadata, kind, false);
    }
    const BATCH: usize = 512;
    const PARALLEL_THRESHOLD: usize = 48;
    let mut total = Size {
        bytes: 0,
        newest: metadata.modified,
    };
    for batch in names.chunks(BATCH) {
        let result = if batch.len() < PARALLEL_THRESHOLD {
            entry_sizes(dir, batch, metadata, kind, true)?
        } else {
            parallel_sizes(dir, batch, metadata, kind)?
        };
        let Bytes(size) = result else {
            return Ok(result);
        };
        total = total.add(size)?;
    }
    Ok(Bytes(total))
}

/// Measures a batch using a bounded number of scoped worker threads.
fn parallel_sizes(
    dir: &Path,
    names: &[OsString],
    parent: &EntryMetadata,
    kind: TreeKind,
) -> io::Result<Measurement> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    std::thread::scope(|scope| {
        let mut chunks = names.chunks(names.len().div_ceil(workers));
        let first = chunks.next().expect("nonempty parallel batch");
        let handles = chunks
            .map(|chunk| {
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || entry_sizes(dir, chunk, parent, kind, false))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let first = entry_sizes(dir, first, parent, kind, false)?;
        let Bytes(mut sum) = first else {
            return Ok(first);
        };
        for handle in handles {
            let result = handle
                .join()
                .map_err(|_| io::Error::other("size worker panicked"))??;
            let Bytes(size) = result else {
                return Ok(result);
            };
            sum = sum.add(size)?;
        }
        Ok(Bytes(sum))
    })
}

/// CMake writes its own Makefiles into the build tree; they don't mark a nested project.
fn generated_makefile(path: &Path) -> bool {
    use std::io::Read;
    if path.file_name().is_none_or(|name| name != "Makefile") {
        return false;
    }
    let mut header = [0; b"# CMAKE generated file: DO NOT EDIT!".len()];
    crate::fs::open_regular(path).is_ok_and(|mut file| {
        file.read_exact(&mut header).is_ok() && &header == b"# CMAKE generated file: DO NOT EDIT!"
    })
}

/// Measures the named entries of `dir` and stops at the first protected or invalid entry.
fn entry_sizes(
    dir: &Path,
    names: &[OsString],
    parent: &EntryMetadata,
    kind: TreeKind,
    may_split: bool,
) -> io::Result<Measurement> {
    let nested_kind = if kind == TreeKind::LinkedCheckoutRoot {
        TreeKind::Contents
    } else {
        kind
    };
    let mut size = Size {
        bytes: 0,
        newest: parent.modified,
    };
    for name in names {
        let path = dir.join(name);
        if name == KEEP_MARKER {
            return Ok(Protected(Protection::KeepMarker));
        }
        let worktree_pointer = kind == TreeKind::LinkedCheckoutRoot && name == ".git";
        if !worktree_pointer && metadata_name(name) {
            return Ok(Protected(Protection::VersionControlMetadata));
        }
        if kind == TreeKind::BuildOutput
            && rules::is_project_manifest(name)
            && !generated_makefile(&path)
        {
            return Ok(Protected(Protection::ProjectManifest));
        }
        let metadata = match EntryMetadata::read_child(&path, parent, |_| true) {
            Ok(Some(metadata)) => metadata,
            Ok(None) => return Ok(Protected(Protection::FilesystemBoundary)),
            Err(error) => return read_error(&path, error),
        };
        let entry_size = match metadata.kind {
            EntryKind::File(bytes) => Size {
                bytes,
                newest: metadata.modified,
            },
            EntryKind::Directory if !worktree_pointer => {
                let result = directory_size(&path, &metadata, nested_kind, may_split)?;
                let Bytes(size) = result else {
                    return Ok(result);
                };
                size
            }
            EntryKind::Symlink if !worktree_pointer => Size {
                bytes: 0,
                newest: metadata.modified,
            },
            _ if worktree_pointer => return Ok(Protected(Protection::InvalidWorktreePointer)),
            _ => return Ok(Protected(Protection::SpecialEntry)),
        };
        size = size.add(entry_size)?;
    }
    Ok(Bytes(size))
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
        // The newest time in a later, parallel batch reaches the total.
        let newest = SystemTime::now() + std::time::Duration::from_secs(3600);
        fs::File::options()
            .write(true)
            .open(wide.join("529"))
            .unwrap()
            .set_modified(newest)
            .unwrap();
        assert_eq!(
            tree_size(temp.path(), TreeKind::Contents).unwrap(),
            Bytes(Size { bytes: 530, newest })
        );
        let nested = wide.join("nested");
        fs::create_dir_all(nested.join(".git")).unwrap();
        assert_eq!(
            tree_size(temp.path(), TreeKind::Contents).unwrap(),
            Protected(Protection::VersionControlMetadata)
        );
    }

    // Opening a directory to set its time needs extra flags on Windows.
    #[cfg(unix)]
    #[test]
    fn newest_includes_the_root_and_nested_directories() {
        use std::time::Duration;
        let temp = tempfile::tempdir().unwrap();
        let sub = temp.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("file"), [1]).unwrap();
        let now = SystemTime::now();
        let set = |path: &Path, age: u64| {
            fs::File::open(path)
                .unwrap()
                .set_modified(now - Duration::from_secs(age))
                .unwrap();
        };
        let newest = |path: &Path| match tree_size(path, TreeKind::Contents).unwrap() {
            Bytes(size) => now.duration_since(size.newest).unwrap().as_secs(),
            Protected(reason) => panic!("{reason}"),
        };
        set(&sub.join("file"), 300);
        set(&sub, 200);
        set(temp.path(), 100);
        assert_eq!(newest(temp.path()), 100);
        set(temp.path(), 400);
        assert_eq!(newest(temp.path()), 200);
        set(&sub, 500);
        assert_eq!(newest(temp.path()), 300);
    }

    #[test]
    fn nested_keep_marker_matches_exact_name_for_all_tree_kinds() {
        let temp = tempfile::tempdir().unwrap();
        let nested = temp.path().join("nested");
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join(".BUILDSHEDKEEP"), [1]).unwrap();
        assert!(matches!(
            tree_size(temp.path(), TreeKind::Contents).unwrap(),
            Bytes(Size { bytes: 1, .. })
        ));
        fs::remove_file(nested.join(".BUILDSHEDKEEP")).unwrap();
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
    fn unreadable_entries_protect_the_tree() {
        use std::os::unix::fs::PermissionsExt;
        // Permission checks do not apply to root, as in the Linux test container.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let locked = temp.path().join("a/locked");
        fs::create_dir_all(&locked).unwrap();
        fs::write(locked.join("file"), [1]).unwrap();
        // Unlistable, then listable but not searchable.
        for mode in [0o000, 0o600] {
            fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).unwrap();
            let result = tree_size(temp.path(), TreeKind::Contents);
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(
                result.unwrap(),
                Protected(Protection::Unreadable),
                "{mode:o}"
            );
        }
        assert_eq!(
            tree_size(&temp.path().join("missing"), TreeKind::Contents).unwrap(),
            Protected(Protection::Unreadable)
        );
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
