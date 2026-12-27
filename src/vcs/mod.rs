//! Git protection: a path is safe to touch only if no enclosing repository
//! tracks it and its owning worktree ignores it. Other VCS markers always protect.
//!
//! Discovery reuses one [`VerifiedWorktrees`] across many paths; cleanup uses a
//! fresh one per small batch, so it sees the current repository state.
//!
//! ```text
//! path ─▶ each ancestor with .git, nearest first
//!           │
//!           ├─ tracked?  read the index once, if its format is known, and look
//!           │            up ASCII paths in memory; anything else is a live
//!           │            `git ls-files` query
//!           │
//!           └─ ignored?  owning worktree only: the path or all its direct entries,
//!                        via one long-lived `git check-ignore --stdin` stream,
//!                        restarted on failure
//! ```
//!
//! Each worktree has its own lock, so threads scanning different repositories
//! do not wait for each other.

mod exclude;
mod git;
mod ignore;
mod index;
pub(crate) mod loose;
pub(crate) mod worktrees;

use crate::protection::Protection;
use crate::{
    Result,
    fs::{present, read_regular},
};
pub(crate) use exclude::exclude;
use git::git_command;
pub(crate) use git::{
    canonical_absolute_path, git, git_marker, git_outputs, git_path, git_read, opaque_checkout,
};
use ignore::IgnoreProcess;
use index::{TrackedPaths, git_tracked};
use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// Metadata of version control systems other than Git, including Sapling,
/// Pijul and Fossil. CVS is left out: its `CVS` could be any directory.
pub(crate) const OTHER_VCS: [&str; 9] = [
    ".hg",
    ".svn",
    ".bzr",
    "_darcs",
    ".jj",
    ".sl",
    ".pijul",
    ".fslckout",
    "_FOSSIL_",
];

/// How many bytes of names Git is asked about at once, which fit into any pipe.
const QUERY_BYTES: usize = 4096;

/// Caches repository checks while discovering paths that may be modified.
#[derive(Default)]
pub(crate) struct VerifiedWorktrees {
    worktrees: Mutex<HashMap<PathBuf, Arc<Mutex<Worktree>>>>,
    /// Directories without a marker in [`OTHER_VCS`], remembered during discovery only.
    unmarked: Option<Mutex<HashSet<PathBuf>>>,
}

/// What is known about one worktree, and its running ignore stream.
#[derive(Default)]
struct Worktree {
    /// None until Git confirmed the worktree.
    index: Option<TrackedPaths>,
    ignore: Option<IgnoreProcess>,
}

/// Spell a path as Git does. An index can still spell it differently on a
/// case-insensitive filesystem.
fn git_relative(path: &Path) -> OsString {
    let mut relative = OsString::new();
    for component in path.components() {
        if !relative.is_empty() {
            relative.push("/");
        }
        relative.push(component.as_os_str());
    }
    relative
}

/// A panic while holding a lock ends the scan anyway, so poison adds nothing.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl VerifiedWorktrees {
    /// For discovery, which may remember more because cleanup checks everything again.
    pub(crate) fn for_discovery() -> Self {
        Self {
            unmarked: Some(Mutex::default()),
            ..Self::default()
        }
    }

    /// Drop what is known about the worktree at `root` and stop its ignore
    /// stream, once every path beneath it was visited.
    pub(crate) fn forget(&self, root: &Path) {
        // Bound to a name so that the lock is released before Git is stopped.
        let _forgotten = lock(&self.worktrees).remove(root);
    }

    fn worktree(&self, root: &Path) -> Arc<Mutex<Worktree>> {
        let mut worktrees = lock(&self.worktrees);
        Arc::clone(worktrees.entry(root.to_owned()).or_default())
    }

    /// Load every repository above `path`, so that [`Self::protection`] answers sooner. That
    /// repeats any error.
    pub(crate) fn prepare(&self, path: &Path) {
        for root in path.ancestors().skip(1) {
            if present(&root.join(".git")).unwrap_or(false) {
                let _ = lock(&self.worktree(root)).load(root);
            }
        }
    }

    /// Find why `path` is protected, considering every repository above it.
    pub(crate) fn protection(&self, path: &Path) -> Result<Option<Protection>> {
        self.ancestor_protection(path, true)
    }

    /// [`Self::protection`], where a query that fails protects too, so that one
    /// unreadable repository does not abort the whole scan.
    pub(crate) fn protection_during_scan(&self, path: &Path) -> Option<Protection> {
        self.protection(path)
            .unwrap_or(Some(Protection::VersionControlMetadata))
    }

    /// Whether `path` lies in a repository that ignores all of it.
    pub(crate) fn ignores(&self, path: &Path) -> bool {
        let mut above = path.ancestors().skip(1);
        above.any(|dir| present(&dir.join(".git")).unwrap_or(false))
            && self.protection_during_scan(path).is_none()
    }

    /// Check enclosing VCS markers and Git repositories for protection.
    fn ancestor_protection(
        &self,
        path: &Path,
        mut check_ignore: bool,
    ) -> Result<Option<Protection>> {
        for ancestor in path.ancestors().skip(1) {
            let unmarked = self.unmarked.as_ref();
            if !unmarked.is_some_and(|known| lock(known).contains(ancestor)) {
                for marker in OTHER_VCS {
                    if present(&ancestor.join(marker))? {
                        return Ok(Some(Protection::NonGitRepository));
                    }
                }
                unmarked.map(|known| lock(known).insert(ancestor.to_owned()));
            }
            if !present(&ancestor.join(".git"))? {
                continue;
            }

            let relative = git_relative(path.strip_prefix(ancestor)?);
            if let Some(reason) = self.repository_protection(ancestor, &relative, check_ignore)? {
                return Ok(Some(reason));
            }
            // Only the owning worktree defines ignore rules; every enclosing index can protect it.
            check_ignore = false;
        }
        Ok(None)
    }

    /// The worktree that owns `path`, if none of its patterns decides whether to
    /// ignore it. One in `info/exclude` then does. Ask for its protection first.
    pub(crate) fn undecided(&self, path: &Path) -> Option<PathBuf> {
        let mut above = path.ancestors().skip(1);
        let root = above.find(|dir| dir.join(".git").exists())?;
        let relative = git_relative(path.strip_prefix(root).ok()?);
        let answer = query(&mut lock(&self.worktree(root)).ignore, root, &relative).ok()?;
        // A pattern cannot hold a line break. On macOS, Git may compose the accents of
        // a name before it compares, but not for the stream asked here.
        let writable = !relative.as_encoded_bytes().contains(&b'\n')
            && (relative.is_ascii() || !cfg!(target_os = "macos"));
        (answer.is_none() && writable).then(|| root.to_owned())
    }

    /// Check whether a path is tracked or not ignored in one Git worktree.
    fn repository_protection(
        &self,
        root: &Path,
        relative: &OsStr,
        check_ignore: bool,
    ) -> Result<Option<Protection>> {
        let worktree = self.worktree(root);
        let mut worktree = lock(&worktree);
        worktree.load(root)?;
        let Worktree { index, ignore } = &mut *worktree;
        if tracks(index.as_ref(), root, relative)? {
            return Ok(Some(Protection::TrackedFiles));
        }
        Ok((check_ignore && !ignored(ignore, root, relative)?).then_some(Protection::NotIgnored))
    }
}

impl Worktree {
    fn load(&mut self, root: &Path) -> Result<()> {
        // Git starts up while the index is read.
        if self.ignore.is_none() {
            self.ignore = Some(IgnoreProcess::start(root)?);
        }
        if self.index.is_none() {
            self.index = Some(read_index(root, &mut self.ignore)?);
        }
        Ok(())
    }
}

/// Read the index of the worktree at `root` once Git confirms the repository.
fn read_index(root: &Path, ignore: &mut Option<IgnoreProcess>) -> Result<TrackedPaths> {
    if let Some(paths) = own_index(root).and_then(|index| TrackedPaths::read(&index)) {
        // Any answer will do.
        query(ignore, root, OsStr::new("."))?;
        return Ok(paths);
    }
    let index = verify(root)?;
    TrackedPaths::read(&index).map_or_else(|| TrackedPaths::list(root), Ok)
}

/// Whether the worktree at `root` tracks `relative` or anything beneath it.
fn tracks(index: Option<&TrackedPaths>, root: &Path, relative: &OsStr) -> Result<bool> {
    let key = relative.as_encoded_bytes();
    if let Some(paths) = index
        && !key.is_empty()
    {
        if key.is_ascii() {
            return Ok(paths.contains(key));
        }
        // Leave other pathspecs to Git, including platform-specific normalization.
        if !paths.may_contain(key) {
            return Ok(false);
        }
    }
    git_tracked(root, relative)
}

/// The index of an ordinary repository at `root`, for which nothing in `.git` names
/// another worktree or directory. Because [`git_command`] keeps Git from looking
/// further up, it can then only accept this very worktree and index, or fail.
fn own_index(root: &Path) -> Option<PathBuf> {
    // Git for Windows may not recognize the spelling of a canonical path.
    if cfg!(windows) || std::env::join_paths(root.parent()).is_err() {
        return None;
    }
    let git_dir = root.join(".git");
    let config = read_regular(&git_dir.join("config"), 1024 * 1024)?.to_ascii_lowercase();
    let elsewhere = config.windows(8).any(|text| text == b"worktree")
        || present(&git_dir.join("commondir")).unwrap_or(true);
    (!elsewhere).then(|| git_dir.join("index"))
}

/// Confirm that `root` is the top level of a worktree, and return its index, which
/// is readable or was never written.
fn verify(root: &Path) -> Result<PathBuf> {
    let output = git(
        root,
        &[
            "rev-parse",
            "--is-inside-work-tree",
            "--show-prefix",
            "--path-format=absolute",
            "--git-path",
            "index",
        ],
        None,
    )?;
    let index = output
        .stdout
        .strip_prefix(b"true\n\n")
        .and_then(|rest| rest.strip_suffix(b"\n"))
        .and_then(git_path)
        .filter(|_| output.status.success())
        .ok_or_else(|| format!("could not verify Git worktree at {root:?}"))?;
    // Without an index nothing looks tracked. Only a repository that never stored
    // an object, not even a borrowed one, is known to track nothing. Objects that
    // are gone or unreadable count as none, but HEAD or a branch still names them.
    if !index_exists(index)? {
        let objects = git(root, &["count-objects", "-v"], None)?;
        let text = String::from_utf8_lossy(&objects.stdout);
        let none = |line: &&str| matches!(*line, "count: 0" | "in-pack: 0");
        // Fails with 1 if there are no references, and otherwise if one is broken.
        let refs = git(root, &["show-ref", "--head"], None)?;
        if text.lines().filter(none).count() != 2
            || text.contains("\nalternate: ")
            || refs.status.code() != Some(1)
        {
            return Err(format!("the Git index is missing: {index:?}").into());
        }
    }
    Ok(index.to_owned())
}

/// Whether there is an index. One that cannot be opened is an error: Git then
/// reports nothing tracked, which would make tracked files look deletable.
fn index_exists(index: &Path) -> Result<bool> {
    // To open a FIFO would wait for whoever writes to it.
    let special = std::fs::metadata(index).is_ok_and(|index| !index.is_file());
    if special {
        return Err(format!("the Git index is not a file: {index:?}").into());
    }
    match std::fs::File::open(index) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound && !present(index)? => Ok(false),
        Err(error) => Err(format!("cannot read Git index {index:?}: {error}").into()),
    }
}

/// Whether Git ignores `relative`, or else every entry directly inside it.
///
/// The second case covers `*.pyc`, `build/*` and the `.gitignore` holding `*`
/// that pytest, mypy and Ruff write into their caches. An ignored directory
/// cannot hold an entry that is not, so one level is enough.
fn ignored(ignore: &mut Option<IgnoreProcess>, root: &Path, relative: &OsStr) -> Result<bool> {
    if query(ignore, root, relative)? == Some(true) {
        return Ok(true);
    }
    let Ok(entries) = std::fs::read_dir(root.join(relative)) else {
        return Ok(false);
    };
    let (mut paths, mut bytes) = (Vec::new(), 0);
    for entry in entries {
        let mut path = relative.to_owned();
        path.push("/");
        path.push(entry?.file_name());
        // With `./` before it and a NUL after.
        bytes += path.len() + 3;
        paths.push(path);
        if bytes >= QUERY_BYTES {
            if !all_ignored(ignore, root, &paths)? {
                return Ok(false);
            }
            (paths, bytes) = (Vec::new(), 0);
        }
    }
    all_ignored(ignore, root, &paths)
}

fn all_ignored(
    ignore: &mut Option<IgnoreProcess>,
    root: &Path,
    paths: &[OsString],
) -> Result<bool> {
    let answers = query_all(ignore, root, paths)?;
    Ok(answers.iter().all(|answer| *answer == Some(true)))
}

/// Ask the worktree's reusable ignore stream about one path; `None` if no pattern matches.
fn query(
    ignore: &mut Option<IgnoreProcess>,
    root: &Path,
    relative: &OsStr,
) -> Result<Option<bool>> {
    Ok(query_all(ignore, root, &[relative])?[0])
}

/// [`query`] for several paths at once. A failed stream is an error and is discarded, so
/// a later query starts a new one.
fn query_all(
    ignore: &mut Option<IgnoreProcess>,
    root: &Path,
    relative: &[impl AsRef<OsStr>],
) -> Result<Vec<Option<bool>>> {
    let paths: Vec<_> = relative
        .iter()
        .map(|path| path.as_ref().as_encoded_bytes())
        .collect();
    let answers = ignore.as_mut().and_then(|process| process.query(&paths));
    if answers.is_none() {
        *ignore = None;
    }
    answers.ok_or_else(|| format!("git check-ignore failed at {root:?}").into())
}

/// Return whether `path` has no protecting VCS ancestor.
pub(crate) fn untracked_in_ancestors(path: &Path) -> Result<bool> {
    Ok(VerifiedWorktrees::default()
        .ancestor_protection(path, false)?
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
    fn a_cache_that_ignores_itself_is_ignored_unless_tracked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        run_git(&root, &["init"]);
        // A parent negation cannot re-include what the nested `*` ignores.
        fs::write(root.join(".gitignore"), "!.pytest_cache/\n").unwrap();
        let cache = root.join(".pytest_cache");
        fs::create_dir(&cache).unwrap();
        fs::write(
            cache.join(".gitignore"),
            "# Created by pytest automatically.\n*\n",
        )
        .unwrap();
        fs::write(cache.join("README.md"), "cache").unwrap();
        let check = || VerifiedWorktrees::default().protection(&cache).unwrap();
        assert_eq!(check(), None);

        // Git takes a leading space literally.
        fs::write(cache.join(".gitignore"), " *\n").unwrap();
        assert_eq!(check(), Some(Protection::NotIgnored));

        fs::write(cache.join(".gitignore"), "*\n!README.md\n").unwrap();
        assert_eq!(check(), Some(Protection::NotIgnored));

        fs::write(cache.join(".gitignore"), "*\n").unwrap();
        run_git(&root, &["add", "--force", "--", ".pytest_cache/README.md"]);
        assert_eq!(check(), Some(Protection::TrackedFiles));
    }

    #[test]
    fn a_directory_is_ignored_when_all_its_entries_are() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        run_git(&root, &["init"]);
        fs::write(root.join(".gitignore"), "*.pyc\ncache/\n!keep.pyc\n").unwrap();
        let output = root.join("__pycache__");
        fs::create_dir_all(output.join("cache")).unwrap();
        fs::write(output.join("cache/any"), "").unwrap();
        fs::write(output.join("a.pyc"), "").unwrap();
        let check = || VerifiedWorktrees::default().protection(&output).unwrap();
        assert_eq!(check(), None);
        for near_miss in ["notes.txt", "keep.pyc", "sub/a.pyc"] {
            let path = output.join(near_miss);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "").unwrap();
            assert_eq!(check(), Some(Protection::NotIgnored), "{near_miss}");
            fs::remove_file(&path).unwrap();
        }
        fs::remove_dir(output.join("sub")).unwrap();
        assert_eq!(check(), None);
        run_git(&root, &["add", "--force", "--", "__pycache__/a.pyc"]);
        assert_eq!(check(), Some(Protection::TrackedFiles));
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_index_fails_closed() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return; // root can read anything
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        run_git(&root, &["init"]);
        fs::write(root.join(".gitignore"), "out/\n").unwrap();
        fs::create_dir(root.join("out")).unwrap();
        fs::write(root.join("out/kept"), "tracked").unwrap();
        run_git(&root, &["add", "--force", "--", ".gitignore", "out/kept"]);
        let index = root.join(".git/index");
        fs::set_permissions(&index, fs::Permissions::from_mode(0o000)).unwrap();
        let result = VerifiedWorktrees::default().protection(&root.join("out"));
        fs::set_permissions(&index, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(result.is_err(), "{result:?}");
        // Nobody writes to this one.
        fs::remove_file(&index).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&index).status();
        assert!(made.unwrap().success());
        assert!(
            VerifiedWorktrees::default()
                .protection(&root.join("out"))
                .is_err()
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

        let index = TrackedPaths::read(&root.join(".git/index")).unwrap();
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
            assert_eq!(index.may_contain(key.as_bytes()), expected, "{key}");
            assert_eq!(
                git_tracked(root, OsStr::new(key)).unwrap(),
                expected,
                "{key}"
            );
        }
        // Whatever Git may spell otherwise can be any name.
        for (key, expected) in [
            ("é", true),
            ("é/DEEP", true),
            ("Mixed/e\u{301}", true),
            ("out/é/file", true),
            ("out/é/other", false),
            ("é/é/é/é", false),
        ] {
            assert_eq!(index.may_contain(key.as_bytes()), expected, "{key}");
        }
    }

    #[test]
    fn every_index_format_is_read_as_git_reads_it_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for args in [&["init"][..], &["init", "--object-format=sha256", "other"]] {
            run_git(root, args);
        }
        for repo in [root.to_owned(), root.join("other")] {
            for index in 0..40 {
                let name = ["a", "dir-b", "é", "later"][index % 4];
                fs::create_dir_all(repo.join(name)).unwrap();
                fs::write(repo.join(name).join("x".repeat(index * 5 + 1)), "").unwrap();
            }
        }
        let read = |repo: &Path| TrackedPaths::read(&repo.join(".git/index"));
        let agrees = |expected: usize| {
            let index = read(root).unwrap();
            let listed = git(root, &["ls-files", "-z"], None).unwrap().stdout;
            let mut names = listed
                .split(|&byte| byte == 0)
                .filter(|name| !name.is_empty());
            assert!(names.all(|name| index.contains(name)));
            assert_eq!(index.len(), expected);
        };
        run_git(root, &["add", "--force", "--", "a", "dir-b", "é"]);
        // The length field of an entry ends at 4095.
        let long = ["n"; 2100].join("/");
        let entry = format!("100644,e69de29bb2d1d6434b8b29ae775ad8c2e48c5391,{long}");
        run_git(root, &["update-index", "--add", "--cacheinfo", &entry]);
        agrees(31);
        for version in ["4", "2"] {
            run_git(root, &["update-index", "--index-version", version]);
            agrees(31);
        }
        // An intended addition has a second field of flags.
        run_git(root, &["add", "--force", "--intent-to-add", "--", "later"]);
        agrees(41);
        run_git(root, &["update-index", "--index-version", "4"]);
        agrees(41);
        let bytes = fs::read(root.join(".git/index")).unwrap();
        for length in [0, 11, 12, 70, bytes.len() / 2, bytes.len() - 1] {
            fs::write(root.join("cut"), &bytes[..length]).unwrap();
            assert!(TrackedPaths::read(&root.join("cut")).is_none(), "{length}");
        }
        run_git(root, &["update-index", "--split-index"]);
        run_git(&root.join("other"), &["add", "--force", "--", "a"]);
        for repo in [root.to_owned(), root.join("other")] {
            assert!(read(&repo).is_none(), "{repo:?}");
            let listed = TrackedPaths::list(&repo).unwrap();
            assert!(listed.contains(b"a/x") && !listed.contains(b"a/y"));
            let repo = repo.canonicalize().unwrap();
            let protection = VerifiedWorktrees::default().protection(&repo.join("a"));
            assert_eq!(protection.unwrap(), Some(Protection::TrackedFiles));
        }
    }

    #[test]
    fn a_repository_that_git_cannot_place_at_its_root_protects() {
        let dir = tempfile::tempdir().unwrap();
        let outer = dir.path().canonicalize().unwrap();
        let inner = outer.join("inner");
        for (root, args) in [(&outer, &["init"][..]), (&outer, &["init", "inner"])] {
            run_git(root, args);
        }
        for root in [&outer, &inner] {
            fs::write(root.join(".gitignore"), "out/\n").unwrap();
            run_git(root, &["add", "--", ".gitignore"]);
        }
        fs::create_dir(inner.join("out")).unwrap();
        let check = || VerifiedWorktrees::default().protection(&inner.join("out"));
        assert_eq!(check().unwrap(), None);
        // Git would otherwise fall back to the outer repository, which ignores `out`, too.
        let head = inner.join(".git/HEAD");
        let text = fs::read(&head).unwrap();
        fs::write(&head, "").unwrap();
        assert!(check().is_err());
        fs::write(&head, text).unwrap();
        run_git(
            &inner,
            &["config", "core.worktree", outer.to_str().unwrap()],
        );
        assert!(check().is_err());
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
        let discovery = VerifiedWorktrees::default();
        assert_eq!(discovery.protection(&root.join("first")).unwrap(), None);
        assert_eq!(discovery.protection(&root.join("second")).unwrap(), None);
        assert!(lock(&discovery.worktree(&root)).index.is_some());
        // Even the first lookups use the ignore stream.
        assert!(lock(&discovery.worktree(&root)).ignore.is_some());
        assert_eq!(
            discovery.protection(&root.join(".gitignore")).unwrap(),
            Some(Protection::TrackedFiles)
        );
        assert_eq!(discovery.protection(&root.join("third")).unwrap(), None);
        assert_eq!(
            discovery.protection(&root.join("keep")).unwrap(),
            Some(Protection::NotIgnored)
        );
        fs::write(root.join(".gitignore"), "*/\n!third/\n").unwrap();
        let fresh = VerifiedWorktrees::default();
        assert_eq!(
            fresh.protection(&root.join("third")).unwrap(),
            Some(Protection::NotIgnored)
        );
        assert_eq!(discovery.protection(&root.join("café")).unwrap(), None);
        run_git(&root, &["add", "--force", "--", "café/file"]);
        for (name, expected) in [
            ("café", Some(Protection::TrackedFiles)),
            ("cafe\u{301}", Some(Protection::TrackedFiles)),
            ("café/other", None),
        ] {
            let fresh = VerifiedWorktrees::default();
            // Only macOS spells both names alike.
            if name.contains("fé") || cfg!(target_os = "macos") {
                assert_eq!(
                    fresh.protection(&root.join(name)).unwrap(),
                    expected,
                    "{name}"
                );
            }
        }

        run_git(&root, &["add", "--force", "--", "second/file"]);
        assert_eq!(
            VerifiedWorktrees::default()
                .protection(&root.join("second"))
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
        let index = TrackedPaths::default();
        let discovery = VerifiedWorktrees::default();
        // This Git command exits immediately without speaking the ignore protocol.
        let process = IgnoreProcess::spawn(git_command(&root, &["version"])).unwrap();
        *lock(&discovery.worktree(&root)) = Worktree {
            index: Some(index),
            ignore: Some(process),
        };

        // A stream failure is an error, which discovery treats as protection.
        assert_eq!(
            discovery.protection_during_scan(&root.join("ignored")),
            Some(Protection::VersionControlMetadata)
        );
        assert!(lock(&discovery.worktree(&root)).ignore.is_none());
        assert_eq!(discovery.protection(&root.join("ignored")).unwrap(), None);
        assert_eq!(
            discovery.protection(&root.join("keep")).unwrap(),
            Some(Protection::NotIgnored)
        );
    }
}
