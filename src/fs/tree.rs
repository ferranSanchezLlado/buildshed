//! Tree sizing that refuses a tree with a protected entry. Sizing also records the
//! newest modification time, from the metadata it already reads.
//!
//! Every entry is checked before it counts:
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
//! Entries are measured in parallel. When several protect the tree, the one
//! reported is the first in directory order, whatever the threads did.

use crate::{
    fs::{
        EntryKind, EntryMetadata,
        list::{Entry, list, visit},
        read_regular, unreadable,
    },
    protection::{KEEP_MARKER, Protection, holds_git_data, metadata_name},
    rules::{self, native::cmake::Download},
};
use std::{ffi::OsStr, io, path::Path, time::SystemTime};

/// Selects how a tree is interpreted during sizing and protection checks.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum TreeKind {
    /// A build output; project manifests are protected.
    BuildOutput,
    /// Ordinary directory contents.
    Contents,
    /// A linked checkout root whose `.git` entry is treated specially.
    LinkedCheckoutRoot,
    /// An unmodified download in a build output: ordinary contents and, if it
    /// was cloned, its `.git` directory.
    Download,
    /// That `.git` directory.
    DownloadGit,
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
fn read_error(path: &Path, error: &io::Error) -> io::Result<Measurement> {
    if unreadable(error) {
        return Ok(Protected(Protection::Unreadable));
    }
    Err(io::Error::new(error.kind(), format!("{path:?}: {error}")))
}

/// Measures a directory tree, returning its size or its protection reason.
pub(crate) fn tree_size(dir: &Path, kind: TreeKind) -> io::Result<Measurement> {
    let metadata = match EntryMetadata::read(dir) {
        Ok(metadata) => metadata,
        Err(error) => return read_error(dir, &error),
    };
    if !matches!(metadata.kind, EntryKind::Directory) {
        return Ok(Protected(Protection::NotDirectory));
    }
    directory_size(dir, &metadata, kind)
}

/// [`tree_size`] of a directory that was just listed as `entries`.
pub(crate) fn listed_size(
    dir: &Path,
    metadata: &EntryMetadata,
    entries: &[Entry],
    kind: TreeKind,
) -> io::Result<Measurement> {
    match holds_git_data(dir, entries) {
        _ if kind == TreeKind::DownloadGit => (),
        Ok(false) => (),
        Ok(true) => return Ok(Protected(Protection::GitAdministrativeDirectory)),
        Err(error) => return read_error(dir, &error),
    }
    let mut total = Size {
        bytes: 0,
        newest: metadata.modified,
    };
    for result in visit(entries, |entry| entry_size(dir, entry, metadata, kind)) {
        match result? {
            Bytes(size) => total = total.add(size)?,
            protected => return Ok(protected),
        }
    }
    Ok(Bytes(total))
}

/// Measures a download that was complete when its tool wrote `stamp`. Whatever is
/// newer was changed since.
pub(crate) fn download_size(dir: &Path, stamp: &Path) -> io::Result<Measurement> {
    let measured = tree_size(dir, TreeKind::Contents)?;
    Ok(match measured {
        Bytes(size)
            if size.newest > EntryMetadata::read(stamp)?.modified
                || status_changed(dir, stamp).unwrap_or(true) =>
        {
            Protected(Protection::ModifiedDependency)
        }
        measured => measured,
    })
}

/// Whether the status of anything in `dir` changed after `stamp` was written. This
/// tells an edit that kept an older modification time, as with `cp -p`. To copy the
/// whole tree or change its permissions renews the status of `stamp` too, and then
/// that of the rest means nothing.
#[cfg(unix)]
fn status_changed(dir: &Path, stamp: &Path) -> io::Result<bool> {
    use std::{fs::Metadata, os::unix::fs::MetadataExt};
    fn any(dir: &Path, later: &impl Fn(&Metadata) -> bool) -> io::Result<bool> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let metadata = entry.metadata()?;
            if later(&metadata) || metadata.is_dir() && any(&entry.path(), later)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    let stamp = stamp.symlink_metadata()?;
    // macOS adds an attribute to an empty file just after its creation.
    let renewed = stamp.ctime() > stamp.mtime() + 1;
    let written = (stamp.mtime(), stamp.mtime_nsec());
    let later = |metadata: &Metadata| (metadata.ctime(), metadata.ctime_nsec()) > written;
    Ok(!renewed && any(dir, &later)?)
}

#[cfg(not(unix))]
fn status_changed(_: &Path, _: &Path) -> io::Result<bool> {
    Ok(false)
}

fn directory_size(dir: &Path, metadata: &EntryMetadata, kind: TreeKind) -> io::Result<Measurement> {
    match list(dir) {
        Ok(entries) => listed_size(dir, metadata, &entries, kind),
        Err(error) => read_error(dir, &error),
    }
}

/// Manifests a build tool wrote itself don't mark a nested project: CMake's
/// Makefiles, and the CMake projects that Meson generates to look up dependencies,
/// FetchContent to download them, and scikit-build to probe the linker. The
/// first bytes of the file must say so. Dune copies those of the project.
fn generated_manifest(dir: &Path, name: &OsStr) -> bool {
    if dir.ancestors().any(dune_context) {
        return true;
    }
    let start = || rules::file::read_prefix(&dir.join(name), 2048).unwrap_or_default();
    if name == "Makefile" {
        return start().starts_with(b"# CMAKE generated file: DO NOT EDIT!");
    }
    if name != "CMakeLists.txt" {
        return false;
    }
    let mut parents = dir.iter().rev().map(|name| name.to_str().unwrap_or(""));
    let parents: [&str; 6] = std::array::from_fn(|_| parents.next().unwrap_or(""));
    let projects = match parents {
        [_, "meson-private", ..] => vec!["MesonTemp ".into(), "CompInfo ".into()],
        [subbuild, "_deps", ..] => {
            let dependency = subbuild.strip_suffix("-subbuild").unwrap_or("");
            vec![format!("{dependency}-populate NONE)")]
        }
        ["src", _, _, _, project, "CMakeTmp"] => vec![format!("{project} C)")],
        _ => return false,
    };
    start()
        .split(|&byte| byte == b'\n')
        .find_map(|line| line.trim_ascii_start().strip_prefix(b"project("))
        .is_some_and(|line| {
            projects
                .iter()
                .any(|name| line.starts_with(name.as_bytes()))
        })
}

/// Whether `dir` is the default context in Dune's `_build`, or what it installs.
/// Dune deletes whatever else it finds there, but nothing elsewhere in `_build`.
fn dune_context(dir: &Path) -> bool {
    (dir.ends_with("_build/default") || dir.ends_with("_build/install"))
        && dir
            .parent()
            .is_some_and(|build| rules::marker(build, ".db=DUNE-"))
}

/// Whether `dir/name` is what Dune writes to stop Git and Mercurial from looking
/// for a repository above its sandboxes: an empty `.git`, and an `.hg` with
/// nothing but this `requires`.
fn dune_guard(dir: &Path, name: &OsStr) -> bool {
    let path = dir.join(name);
    dir.ends_with("_build/.sandbox")
        && (name == ".git" && read_regular(&path, 0).is_some()
            || name == ".hg"
                && list(&path).is_ok_and(|entries| entries.len() == 1)
                && read_regular(&path.join("requires"), 64)
                    .is_some_and(|text| text == b"Escaping the Dune sandbox"))
}

/// Checks and measures one entry of `dir`.
fn entry_size(
    dir: &Path,
    Entry { name, metadata }: &Entry,
    parent: &EntryMetadata,
    kind: TreeKind,
) -> io::Result<Measurement> {
    if name.eq_ignore_ascii_case(KEEP_MARKER) {
        return Ok(Protected(Protection::KeepMarker));
    }
    let worktree_pointer = kind == TreeKind::LinkedCheckoutRoot && name == ".git";
    let cloned = kind == TreeKind::Download && name == ".git";
    if !worktree_pointer && !cloned && metadata_name(name) && !dune_guard(dir, name) {
        return Ok(Protected(Protection::VersionControlMetadata));
    }
    if kind == TreeKind::BuildOutput
        && rules::is_project_manifest(name)
        && !generated_manifest(dir, name)
    {
        return Ok(Protected(Protection::ProjectManifest));
    }
    let metadata = match metadata {
        Ok(metadata) => metadata,
        Err(error) => return read_error(&dir.join(name), error),
    };
    if metadata.crosses_from(parent) {
        return Ok(Protected(Protection::FilesystemBoundary));
    }
    let bytes = match metadata.kind {
        EntryKind::File(bytes) => bytes,
        _ if worktree_pointer => return Ok(Protected(Protection::InvalidWorktreePointer)),
        EntryKind::Directory => {
            let path = dir.join(name);
            let kind = match kind {
                TreeKind::Download if cloned => TreeKind::DownloadGit,
                TreeKind::BuildOutput => match rules::native::cmake::download(&path) {
                    Some(Download::Clone) => TreeKind::Download,
                    Some(Download::Archive(stamp)) => return download_size(&path, &stamp),
                    Some(Download::Unverified) => {
                        return Ok(Protected(Protection::ModifiedDependency));
                    }
                    None => kind,
                },
                _ => TreeKind::Contents,
            };
            return directory_size(&path, metadata, kind);
        }
        EntryKind::Symlink => 0,
        EntryKind::Special => return Ok(Protected(Protection::SpecialEntry)),
    };
    Ok(Bytes(Size {
        bytes,
        newest: metadata.modified,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn wide_and_nested_directories_all_pass_protection_checks() {
        let temp = tempfile::tempdir().unwrap();
        // Cargo-like layout: the root is narrow; the wide directory is deeper.
        let wide = temp.path().join("debug/deps");
        fs::create_dir_all(&wide).unwrap();
        for i in 0..530 {
            fs::write(wide.join(i.to_string()), [1]).unwrap();
        }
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

    #[test]
    fn the_first_protection_in_directory_order_is_reported() {
        let temp = tempfile::tempdir().unwrap();
        for index in 0..40 {
            let (deep, marker) = (temp.path().join(format!("{index}/a/b")), index % 2 == 0);
            fs::create_dir_all(&deep).unwrap();
            fs::write(deep.join(if marker { KEEP_MARKER } else { ".hg" }), "").unwrap();
        }
        let first = fs::read_dir(temp.path()).unwrap().next().unwrap().unwrap();
        let index: u32 = first.file_name().to_str().unwrap().parse().unwrap();
        let expected = match index % 2 {
            0 => Protection::KeepMarker,
            _ => Protection::VersionControlMetadata,
        };
        for _ in 0..20 {
            assert_eq!(
                tree_size(temp.path(), TreeKind::Contents).unwrap(),
                Protected(expected)
            );
        }
    }

    #[test]
    fn manifests_written_by_build_tools_are_not_nested_projects() {
        let temp = tempfile::tempdir().unwrap();
        let measure = || tree_size(temp.path(), TreeKind::BuildOutput).unwrap();
        let write = |dir: &str, text: &str| {
            let dir = temp.path().join(dir);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("CMakeLists.txt"), text).unwrap();
            dir
        };
        let dependency =
            "\ncmake_minimum_required(VERSION ${CMAKE_VERSION})\nproject(MesonTemp LANGUAGES C)\n";
        write("meson-private/cmake_ZLIB", dependency);
        write(
            "meson-private/__CMake_compiler_info__",
            "\ncmake_minimum_required(VERSION 3.10)\nproject(CompInfo C CXX)\n",
        );
        assert!(matches!(measure(), Bytes(_)));
        // FetchContent's download of a dependency, and scikit-build's linker probe.
        write(
            "_deps/fmt-subbuild",
            &format!(
                "# License\n{}\ncmake_minimum_required(VERSION 3.31.6)\nproject(fmt-populate NONE)\n",
                "# comment\n".repeat(60)
            ),
        );
        write(
            "CMakeTmp/weak_link/no_flag/MODULE/SHARED/src",
            "\n      cmake_minimum_required(VERSION 3.31.6)\n      project(weak_link C)\n",
        );
        assert!(matches!(measure(), Bytes(_)));
        // Neither the place nor the text is enough alone.
        let handwritten = "cmake_minimum_required(VERSION 3.10)\nproject(local CXX)\n";
        for (dir, text) in [
            ("meson-private/local", handwritten),
            ("subprojects/zlib", dependency),
            ("_deps/zlib", dependency),
            ("CMakeTmp/local", handwritten),
        ] {
            let project = write(dir, text);
            assert_eq!(measure(), Protected(Protection::ProjectManifest), "{dir}");
            fs::remove_dir_all(project).unwrap();
        }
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
    fn nested_keep_marker_matches_in_any_case_for_all_tree_kinds() {
        let temp = tempfile::tempdir().unwrap();
        let nested = temp.path().join("nested");
        fs::create_dir(&nested).unwrap();
        // A case-insensitive filesystem finds the marker under any spelling.
        fs::create_dir(nested.join(".BuildshedKeep")).unwrap();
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
