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
//! Directories are read in batches of 512 entries. A batch of 48 or more is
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
    fs::{EntryKind, EntryMetadata},
    protection::{KEEP_MARKER, Protection, administrative_dir, metadata_name},
    rules,
};
use std::{fs, io, path::Path, time::SystemTime};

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

/// Measures a directory tree, returning its size or its protection reason.
pub(crate) fn tree_size(dir: &Path, kind: TreeKind) -> io::Result<Measurement> {
    let metadata = EntryMetadata::read(dir)?;
    if !matches!(metadata.kind, EntryKind::Directory) {
        return Ok(Protected(Protection::NotDirectory));
    }
    directory_size(dir, &metadata, kind, true)
}

/// Measures a directory's entries, splitting them into parallel batches if allowed.
fn directory_size(
    dir: &Path,
    metadata: &EntryMetadata,
    kind: TreeKind,
    may_split: bool,
) -> io::Result<Measurement> {
    if administrative_dir(dir)? {
        return Ok(Protected(Protection::GitAdministrativeDirectory));
    }
    let mut entries = fs::read_dir(dir)?;
    if !may_split {
        return entry_sizes(entries, metadata, kind, false);
    }
    const BATCH: usize = 512;
    const PARALLEL_THRESHOLD: usize = 48;
    let mut batch = Vec::new();
    let mut total = Size {
        bytes: 0,
        newest: metadata.modified,
    };
    loop {
        for entry in entries.by_ref().take(BATCH) {
            batch.push(entry?);
        }
        let result = if batch.len() < PARALLEL_THRESHOLD {
            entry_sizes(batch.iter().map(Ok), metadata, kind, true)?
        } else {
            parallel_sizes(&batch, metadata, kind)?
        };
        let Bytes(size) = result else {
            return Ok(result);
        };
        total = total.add(size)?;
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
    let mut size = Size {
        bytes: 0,
        newest: parent.modified,
    };
    for entry in entries {
        let entry = entry?;
        let entry = entry.borrow();
        let path = entry.path();
        let name = path.file_name().expect("directory entry has a filename");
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
        let Some(metadata) = EntryMetadata::read_child(&path, parent, |_| true)? else {
            return Ok(Protected(Protection::FilesystemBoundary));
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
        fs::write(nested.join(".PURGOKEEP"), [1]).unwrap();
        assert!(matches!(
            tree_size(temp.path(), TreeKind::Contents).unwrap(),
            Bytes(Size { bytes: 1, .. })
        ));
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
