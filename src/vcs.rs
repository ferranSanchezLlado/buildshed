//! Git index and ignore queries. Discovery can reuse snapshots; cleanup verifies each path afresh.

use crate::protection::Protection;
mod ignore;
mod index;

use crate::{Result, file_io::present};
use ignore::IgnoreProcess;
use index::{INDEX_LIMIT, TOTAL_INDEX_LIMIT, TrackedPaths, git_tracked};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Output, Stdio},
};

pub(crate) const OTHER_VCS: [&str; 5] = [".hg", ".svn", ".bzr", "_darcs", ".jj"];

/// Run Git in `root` with repository hooks and inherited Git overrides disabled.
pub(crate) fn git(root: &Path, args: &[&str], path: Option<&OsStr>) -> std::io::Result<Output> {
    git_command(root, args).args(path).output()
}

/// For queries that only need to know whether Git reported anything, drain
/// stdout without retaining a potentially large list of files or references.
/// Returns the command status and whether any stdout bytes were produced.
pub(crate) fn git_has_output(
    root: &Path,
    args: &[&str],
    path: Option<&OsStr>,
) -> std::io::Result<(ExitStatus, bool)> {
    let mut child = git_command(root, args)
        .args(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let bytes = std::io::copy(
        &mut child.stdout.take().expect("piped stdout"),
        &mut std::io::sink(),
    );
    if bytes.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    Ok((status, bytes? != 0))
}

/// Build a Git command with safe, deterministic environment defaults.
fn git_command(root: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .args([
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "-c",
            DISABLED_HOOKS_CONFIG,
        ])
        .args(args);
    for (key, _) in std::env::vars_os() {
        if key
            .as_encoded_bytes()
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"GIT_"))
        {
            cmd.env_remove(key);
        }
    }
    cmd
}

#[cfg(unix)]
const DISABLED_HOOKS_CONFIG: &str = "core.hooksPath=/dev/null";
#[cfg(windows)]
const DISABLED_HOOKS_CONFIG: &str = "core.hooksPath=NUL";

#[derive(Default)]
/// Caches repository checks while discovering paths that may be modified.
pub(crate) struct VerifiedWorktrees {
    roots: HashMap<PathBuf, IndexCache>,
    index_bytes: usize,
    ignore: Option<(PathBuf, Option<IgnoreProcess>)>,
}

enum IndexCache {
    Pending,
    Ready(TrackedPaths),
    Unavailable,
}

impl VerifiedWorktrees {
    /// Find why `path` is protected, considering repositories at and above `parent`.
    pub(crate) fn protection(&mut self, parent: &Path, path: &Path) -> Result<Option<Protection>> {
        self.ancestor_protection(parent, path, true)
    }

    /// Check whether a path is tracked, using a bounded index cache when available.
    fn tracked(&mut self, root: &Path, relative: &OsStr, key: Option<&[u8]>) -> Result<bool> {
        // The first lookup is always live, including when apply uses a fresh verifier.
        if let Some(key) = key
            && let Some(state @ IndexCache::Pending) = self.roots.get_mut(root)
        {
            let limit = INDEX_LIMIT.min(TOTAL_INDEX_LIMIT - self.index_bytes);
            if let Some(index) = TrackedPaths::read(root, limit) {
                let tracked = index.contains(key);
                self.index_bytes += index.bytes_used();
                *state = IndexCache::Ready(index);
                return Ok(tracked);
            }
            *state = IndexCache::Unavailable;
        }
        git_tracked(root, relative)
    }

    /// Check ignore status using the reusable stream, falling back to a Git query.
    fn ignored(&mut self, root: &Path, relative: &OsStr) -> Result<bool> {
        let (_, process) = self
            .ignore
            .get_or_insert_with(|| (root.to_owned(), IgnoreProcess::start(root)));
        if let Some(ignored) = process
            .as_mut()
            .and_then(|process| process.query(relative.as_encoded_bytes()))
        {
            return Ok(ignored);
        }
        // Do not retry a failed stream until the owning worktree changes.
        *process = None;
        ignore_status(root, git_check_ignore(root, relative)?)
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
        let cached = match (state, key) {
            (Some(IndexCache::Ready(index)), Some(key)) => Some(index.contains(key)),
            _ => None,
        };
        if check_ignore
            && self
                .ignore
                .as_ref()
                .is_some_and(|(root, _)| root != ancestor)
        {
            self.ignore = None;
        }
        if let Some(tracked) = cached {
            if tracked {
                return Ok(Some(Protection::TrackedFiles));
            }
            return Ok((check_ignore && !self.ignored(ancestor, relative)?)
                .then_some(Protection::NotIgnored));
        }

        // These checks are independent reads. Bound concurrency to three commands:
        // root verification (when needed), index lookup, and owning ignore lookup.
        let need_verify = state.is_none();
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
            let ignored =
                check_ignore.then(|| scope.spawn(|| git_check_ignore(ancestor, relative)));
            let tracked = self.tracked(ancestor, relative, key);
            let worktree = worktree.map(join_git).transpose()?;
            let ignored = ignored.map(join_git).transpose()?;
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

        match ignored {
            Some(output) => {
                Ok((!ignore_status(ancestor, output)?).then_some(Protection::NotIgnored))
            }
            None => Ok(None),
        }
    }
}

/// Run `git check-ignore` for a path treated as a literal relative operand.
fn git_check_ignore(root: &Path, relative: &OsStr) -> std::io::Result<Output> {
    let mut operand = OsString::from("./");
    operand.push(relative);
    git(root, &["check-ignore", "-q", "--"], Some(&operand))
}

/// Convert `git check-ignore` exit status to whether the path is ignored.
fn ignore_status(root: &Path, output: Output) -> Result<bool> {
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!("git check-ignore failed at {root:?}").into()),
    }
}

/// Join a scoped Git query worker and convert a panic into an I/O error.
fn join_git(
    worker: std::thread::ScopedJoinHandle<'_, std::io::Result<Output>>,
) -> std::io::Result<Output> {
    worker
        .join()
        .map_err(|_| std::io::Error::other("Git query worker panicked"))?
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
        fs::write(root.join(".gitignore"), "first/\nsecond/\nthird/\n").unwrap();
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
        assert!(discovery.ignore.is_none());
        assert_eq!(
            discovery
                .protection(&root, &root.join(".gitignore"))
                .unwrap(),
            Some(Protection::TrackedFiles)
        );
        assert!(discovery.ignore.is_none());
        assert_eq!(
            discovery.protection(&root, &root.join("third")).unwrap(),
            None
        );
        assert_eq!(
            discovery.protection(&root, &root.join("keep")).unwrap(),
            Some(Protection::NotIgnored)
        );
        assert!(matches!(discovery.ignore, Some((_, Some(_)))));
        fs::write(root.join(".gitignore"), "*/\n!third/\n").unwrap();
        let mut fresh = VerifiedWorktrees::default();
        assert_eq!(
            fresh.protection(&root, &root.join("third")).unwrap(),
            Some(Protection::NotIgnored)
        );
        assert!(fresh.ignore.is_none());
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
    fn broken_ignore_stream_falls_back_to_live_git_status() {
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
        discovery.ignore = Some((root.clone(), Some(process)));

        assert_eq!(
            discovery.protection(&root, &root.join("ignored")).unwrap(),
            None
        );
        assert!(matches!(discovery.ignore, Some((_, None))));
        assert_eq!(
            discovery.protection(&root, &root.join("keep")).unwrap(),
            Some(Protection::NotIgnored)
        );
    }
}
