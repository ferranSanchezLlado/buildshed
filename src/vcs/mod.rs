//! Git protection: a path is safe to touch only if no enclosing repository
//! tracks it and its owning worktree ignores it. Other VCS markers always protect.
//!
//! Discovery reuses one [`VerifiedWorktrees`] across many paths; cleanup uses a
//! fresh one per path, so it always sees the current repository state.
//!
//! ```text
//! path ─▶ each ancestor with .git, nearest first
//!           │
//!           ├─ tracked?  first query in a worktree: live `git ls-files`
//!           │            next query: load the index once, if it fits the budget
//!           │            (4 MiB per worktree, 16 MiB total), then look up ASCII
//!           │            paths in memory; anything else stays a live query
//!           │
//!           └─ ignored?  owning worktree only, via one long-lived
//!                        `git check-ignore --stdin` stream, restarted on failure
//! ```

mod git;
mod ignore;
mod index;
pub(crate) mod worktrees;

use crate::protection::Protection;
use crate::{Result, fs::present};
pub(crate) use git::{
    canonical_absolute_path, git, git_marker, git_outputs, git_path, git_read, opaque_checkout,
};
use git::{git_command, join_git};
use ignore::IgnoreProcess;
use index::{INDEX_LIMIT, TOTAL_INDEX_LIMIT, TrackedPaths, git_tracked};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
};

/// Metadata directories of version control systems other than Git.
pub(crate) const OTHER_VCS: [&str; 5] = [".hg", ".svn", ".bzr", "_darcs", ".jj"];

/// Caches repository checks while discovering paths that may be modified.
#[derive(Default)]
pub(crate) struct VerifiedWorktrees {
    roots: HashMap<PathBuf, IndexCache>,
    index_bytes: usize,
    /// The ignore stream of the most recently queried owning worktree.
    ignore: Option<(PathBuf, IgnoreProcess)>,
}

/// Per-worktree index state; a worktree has an entry once `git rev-parse` verified it.
enum IndexCache {
    /// Verified; the next tracked query loads the index.
    Pending,
    Ready(TrackedPaths),
    /// Too large or unreadable; every query asks Git.
    Unavailable,
}

impl VerifiedWorktrees {
    /// Find why `path` is protected, considering repositories at and above `parent`.
    pub(crate) fn protection(&mut self, parent: &Path, path: &Path) -> Result<Option<Protection>> {
        self.ancestor_protection(parent, path, true)
    }

    /// Check enclosing VCS markers and Git repositories for protection.
    fn ancestor_protection(
        &mut self,
        parent: &Path,
        path: &Path,
        mut check_ignore: bool,
    ) -> Result<Option<Protection>> {
        for ancestor in parent.ancestors() {
            for marker in OTHER_VCS {
                if present(&ancestor.join(marker))? {
                    return Ok(Some(Protection::NonGitRepository));
                }
            }
            if !present(&ancestor.join(".git"))? {
                continue;
            }

            // An index can spell a path differently on a case-insensitive filesystem.
            let mut relative = OsString::new();
            for component in path.strip_prefix(ancestor)?.components() {
                if !relative.is_empty() {
                    relative.push("/");
                }
                relative.push(component.as_os_str());
            }
            if let Some(reason) = self.repository_protection(ancestor, &relative, check_ignore)? {
                return Ok(Some(reason));
            }
            // Only the owning worktree defines ignore rules; every enclosing index can protect it.
            check_ignore = false;
        }
        Ok(None)
    }

    /// Check whether a path is tracked or not ignored in one Git worktree.
    fn repository_protection(
        &mut self,
        ancestor: &Path,
        relative: &OsStr,
        check_ignore: bool,
    ) -> Result<Option<Protection>> {
        // Leave non-ASCII pathspecs to Git, including platform-specific normalization.
        let bytes = relative.as_encoded_bytes();
        let key = (!bytes.is_empty() && bytes.is_ascii()).then_some(bytes);
        let state = self.roots.get(ancestor);
        if let (Some(IndexCache::Ready(index)), Some(key)) = (state, key) {
            if index.contains(key) {
                return Ok(Some(Protection::TrackedFiles));
            }
            return Ok(
                (check_ignore && !ignored(&mut self.ignore, ancestor, relative)?)
                    .then_some(Protection::NotIgnored),
            );
        }

        // These checks are independent reads. Bound concurrency to three commands:
        // root verification (when needed), index lookup, and owning ignore lookup.
        let need_verify = state.is_none();
        let Self {
            roots,
            index_bytes,
            ignore,
        } = self;
        let (worktree, tracked, ignored) = std::thread::scope(|scope| {
            let worktree = need_verify.then(|| {
                scope.spawn(|| {
                    git(
                        ancestor,
                        &["rev-parse", "--is-inside-work-tree", "--show-prefix"],
                        None,
                    )
                })
            });
            let ignored = check_ignore.then(|| scope.spawn(|| ignored(ignore, ancestor, relative)));
            let tracked = tracked(roots, index_bytes, ancestor, relative, key);
            let worktree = worktree.map(join_git).transpose()?;
            let ignored = ignored.map(join_git);
            Ok::<_, Box<dyn std::error::Error>>((worktree, tracked?, ignored))
        })?;

        if let Some(worktree) = worktree {
            if !worktree.status.success() || worktree.stdout != b"true\n\n" {
                return Err(format!("could not verify Git worktree at {ancestor:?}").into());
            }
            self.roots.insert(ancestor.to_owned(), IndexCache::Pending);
        }
        if tracked {
            return Ok(Some(Protection::TrackedFiles));
        }
        Ok((ignored.transpose()? == Some(false)).then_some(Protection::NotIgnored))
    }
}

/// Check whether a path is tracked. The first lookup in a worktree is always live,
/// including when apply uses a fresh verifier; the next one fills the bounded index cache.
fn tracked(
    roots: &mut HashMap<PathBuf, IndexCache>,
    index_bytes: &mut usize,
    root: &Path,
    relative: &OsStr,
    key: Option<&[u8]>,
) -> Result<bool> {
    if let Some(key) = key
        && let Some(state @ IndexCache::Pending) = roots.get_mut(root)
    {
        let limit = INDEX_LIMIT.min(TOTAL_INDEX_LIMIT - *index_bytes);
        if let Some(index) = TrackedPaths::read(root, limit) {
            let tracked = index.contains(key);
            *index_bytes += index.bytes_used();
            *state = IndexCache::Ready(index);
            return Ok(tracked);
        }
        *state = IndexCache::Unavailable;
    }
    git_tracked(root, relative)
}

/// Check ignore status with the owning worktree's reusable stream. A failed
/// stream is an error and is discarded, so a later query starts a new one.
fn ignored(
    ignore: &mut Option<(PathBuf, IgnoreProcess)>,
    root: &Path,
    relative: &OsStr,
) -> io::Result<bool> {
    if !matches!(ignore, Some((owner, _)) if owner == root) {
        // Stop the previous stream before starting another.
        *ignore = None;
        *ignore = Some((root.to_owned(), IgnoreProcess::start(root)?));
    }
    let answer = ignore
        .as_mut()
        .and_then(|(_, process)| process.query(relative.as_encoded_bytes()));
    if answer.is_none() {
        *ignore = None;
    }
    answer.ok_or_else(|| io::Error::other(format!("git check-ignore failed at {root:?}")))
}

/// Return whether `path` has no protecting VCS ancestor.
pub(crate) fn untracked_in_ancestors(parent: &Path, path: &Path) -> Result<bool> {
    Ok(VerifiedWorktrees::default()
        .ancestor_protection(parent, path, false)?
        .is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn run_git(root: &Path, args: &[&str]) {
        let output = git(root, args, None).unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn cached_index_agrees_with_literal_icase_pathspecs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        run_git(root, &["init"]);
        for name in [
            "Out-old/file",
            "Out/Deep/File",
            "Exact",
            "[Literal]/file",
            "Mixed/é",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "tracked").unwrap();
        }
        run_git(root, &["add", "--force", "--", "."]);

        assert!(TrackedPaths::read(root, 4).is_none());
        let index = TrackedPaths::read(root, INDEX_LIMIT).unwrap();
        for (key, expected) in [
            ("out", true),
            ("OUT/DEEP", true),
            ("out/de", false),
            ("EXACT", true),
            ("exact/child", false),
            ("[literal]", true),
            ("lit*", false),
            ("mix", false),
            ("MIXED", true),
        ] {
            assert_eq!(index.contains(key.as_bytes()), expected, "{key}");
            assert_eq!(
                git_tracked(root, OsStr::new(key)).unwrap(),
                expected,
                "{key}"
            );
        }
    }

    #[test]
    fn discovery_reuses_git_queries_but_fresh_verifiers_see_edits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        run_git(&root, &["init"]);
        fs::write(root.join(".gitignore"), "first/\nsecond/\nthird/\ncafé/\n").unwrap();
        for name in ["first", "second", "third", "café"] {
            fs::create_dir(root.join(name)).unwrap();
            fs::write(root.join(name).join("file"), "payload").unwrap();
        }

        run_git(&root, &["add", "--", ".gitignore"]);
        let mut discovery = VerifiedWorktrees::default();
        assert_eq!(
            discovery.protection(&root, &root.join("first")).unwrap(),
            None
        );
        assert!(matches!(
            discovery.roots.get(&root),
            Some(IndexCache::Pending)
        ));
        assert_eq!(
            discovery.protection(&root, &root.join("second")).unwrap(),
            None
        );
        assert!(matches!(
            discovery.roots.get(&root),
            Some(IndexCache::Ready(_))
        ));
        // Even the first lookups use the ignore stream.
        assert!(discovery.ignore.is_some());
        assert_eq!(
            discovery
                .protection(&root, &root.join(".gitignore"))
                .unwrap(),
            Some(Protection::TrackedFiles)
        );
        assert_eq!(
            discovery.protection(&root, &root.join("third")).unwrap(),
            None
        );
        assert_eq!(
            discovery.protection(&root, &root.join("keep")).unwrap(),
            Some(Protection::NotIgnored)
        );
        fs::write(root.join(".gitignore"), "*/\n!third/\n").unwrap();
        let mut fresh = VerifiedWorktrees::default();
        assert_eq!(
            fresh.protection(&root, &root.join("third")).unwrap(),
            Some(Protection::NotIgnored)
        );
        assert_eq!(
            discovery.protection(&root, &root.join("café")).unwrap(),
            None
        );
        run_git(&root, &["add", "--force", "--", "café/file"]);
        assert_eq!(
            discovery.protection(&root, &root.join("café")).unwrap(),
            Some(Protection::TrackedFiles)
        );

        run_git(&root, &["add", "--force", "--", "second/file"]);
        assert_eq!(
            VerifiedWorktrees::default()
                .protection(&root, &root.join("second"))
                .unwrap(),
            Some(Protection::TrackedFiles)
        );
    }

    #[test]
    fn broken_ignore_stream_protects_and_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        run_git(&root, &["init"]);
        fs::write(root.join(".gitignore"), "*\n!keep\n").unwrap();
        let index = TrackedPaths::read(&root, INDEX_LIMIT).unwrap();
        let mut discovery = VerifiedWorktrees::default();
        discovery
            .roots
            .insert(root.clone(), IndexCache::Ready(index));
        // This Git command exits immediately without speaking the ignore protocol.
        let process = IgnoreProcess::spawn(git_command(&root, &["version"])).unwrap();
        discovery.ignore = Some((root.clone(), process));

        // A stream failure is an error, which discovery treats as protection.
        assert_eq!(
            crate::scan::removal::protection_during_scan(
                &mut discovery,
                &root,
                &root.join("ignored")
            ),
            Some(Protection::VersionControlMetadata)
        );
        assert!(discovery.ignore.is_none());
        assert_eq!(
            discovery.protection(&root, &root.join("ignored")).unwrap(),
            None
        );
        assert_eq!(
            discovery.protection(&root, &root.join("keep")).unwrap(),
            Some(Protection::NotIgnored)
        );
    }
}
