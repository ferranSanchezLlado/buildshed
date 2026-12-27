//! What `clean` changes, recorded in `.buildshed` beneath the scan root. Once the tree
//! has moved, [`restore`](crate::restore) must still be able to read it.
//!
//! ```text
//! confirm ─▶ list installed versions in saved/, fsync
//!         ─▶ append the whole plan to log.jsonl, fsync ─▶ change
//! each batch of archives durable ─▶ append their sizes, fsync ─▶ remove the files
//! ```
//!
//! The plan is recorded before its first change, so no crash leaves a change
//! unrecorded. A record may therefore describe a change that never happened, or
//! was undone since. `clean` also records the linked worktrees that stay: once the
//! tree has moved, only the log knows which repository each belongs to.
//!
//! The log travels with its tree, so it is untrusted: a changed path must lie
//! beneath the root without passing through a link.

use crate::{
    Result, compression,
    fs::{RelativePath, is_canonical, open_append, present, read_regular},
    protection::metadata_name,
    rules::versions::{is_made_with, plain},
    scan::{PathRecord, plural},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// The directory in a scan root that holds its log. Never scanned.
pub(crate) const DIR: &str = ".buildshed";
const LOG: &str = "log.jsonl";
/// Lists of installed versions, all in one directory within [`DIR`].
pub(crate) const SAVED: &str = "saved";
/// For whoever finds the tree and does not know buildshed.
const README: &str = "\
buildshed prepared this directory tree for archival. Keep this directory with it.
https://github.com/ferranSanchezLlado/buildshed

log.jsonl lists the build outputs that were deleted, with how to make them again, and the
files that were compressed. saved/ holds the versions of the packages that were installed.

  buildshed restore --check DIR   tests every archive, changing nothing
  buildshed restore DIR           unpacks the files, and says what to rebuild

Without buildshed, `zstd -d FILE.zst` unpacks one file. Each line of the log is JSON.
";

/// `restore` reads the log into memory, so `clean` never lets it grow past this.
const LIMIT: u64 = 64 << 20;

/// One change. Paths are relative to the root, except a worktree outside it.
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Record<'a> {
    Deleted {
        path: PathRecord<'a>,
        hint: Cow<'a, str>,
        /// The compiler or interpreter, with its version.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        made_with: Option<Cow<'a, str>>,
        /// The name of its list in [`SAVED`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        saved: Option<Cow<'a, str>>,
    },
    Compressed {
        path: PathRecord<'a>,
    },
    /// The archive is durable, so the file goes next.
    Archived {
        path: PathRecord<'a>,
        /// Of the file, not of its archive.
        bytes: u64,
    },
    /// Ends an earlier `Compressed` or `Archived`.
    Restored {
        path: PathRecord<'a>,
    },
    Worktree {
        path: PathRecord<'a>,
        /// The repository that keeps the branch; empty for the root itself.
        owner: PathRecord<'a>,
        branch: Cow<'a, str>,
        /// Where the branch was.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<Cow<'a, str>>,
    },
    /// One that stayed, and loses its owner when the tree moves.
    LinkedWorktree {
        path: PathRecord<'a>,
        owner: PathRecord<'a>,
    },
}

#[cfg(windows)]
impl Record<'_> {
    /// Separate with `/`, so that the tree can be restored on another system.
    fn portable(mut self) -> Self {
        let (path, owner) = match &mut self {
            Self::Deleted { path, .. }
            | Self::Compressed { path }
            | Self::Archived { path, .. }
            | Self::Restored { path } => (path, None),
            Self::Worktree { path, owner, .. } | Self::LinkedWorktree { path, owner } => {
                (path, Some(owner))
            }
        };
        for path in std::iter::once(path).chain(owner) {
            // A verbatim path, of a worktree outside the root, allows only `\`.
            if let PathRecord::Text(text) = path
                && !text.starts_with(r"\\")
            {
                *text = text.replace('\\', "/").into();
            }
        }
        self
    }
}

/// The directory `name` in `parent`, created if needed.
fn directory(parent: &Path, name: &str) -> Result<PathBuf> {
    let dir = parent.join(name);
    if !present(&dir)? && is_canonical(parent)? {
        fs::create_dir(&dir)?;
    }
    if !is_canonical(&dir)? {
        return Err(format!("{dir:?} is a link").into());
    }
    Ok(dir)
}

/// [`DIR`] in `root`, ignored by Git.
fn own_directory(root: &Path) -> Result<PathBuf> {
    let dir = directory(root, DIR)?;
    for (name, text) in [(".gitignore", "*\n"), ("README.txt", README)] {
        let path = dir.join(name);
        if !present(&path)? {
            fs::write(path, text)?;
        }
    }
    Ok(dir)
}

/// Write `list`, the versions installed in `output`, to a file of `root`, and return its
/// name: its [`digest`], and what the output is called in plain ASCII. Durable after
/// [`append`].
///
/// # Errors
/// `clean` must not change anything if this fails.
pub(crate) fn save(root: &Path, output: &Path, extension: &str, list: &[u8]) -> Result<String> {
    let write = || -> Result<String> {
        let dir = directory(&own_directory(root)?, SAVED)?;
        let odd = |c: char| !c.is_ascii_alphanumeric() && !"._-".contains(c);
        let stem = output.to_string_lossy().replace(odd, "-");
        // The end says more than the start, and a name may not be too long.
        let stem = &stem[stem.len().saturating_sub(100)..];
        let name = format!("{}-{stem}.{extension}", digest(list));
        let path = dir.join(&name);
        if is_whole(&path) {
            return Ok(name);
        }
        if present(&path)? {
            // A full disk may have cut it short.
            fs::remove_file(&path)?;
        }
        let mut file = fs::File::create_new(path)?;
        file.write_all(list)?;
        compression::sync_before(&file)?;
        #[cfg(unix)]
        compression::sync_before(&fs::File::open(&dir)?)?;
        Ok(name)
    };
    write().map_err(|error| format!("cannot save the versions in {output:?}: {error}").into())
}

/// Durably append `records` to the log of `root`, creating it if needed.
///
/// # Errors
/// `clean` must not change anything if this fails.
pub(crate) fn append<'a>(root: &Path, records: impl Iterator<Item = Record<'a>>) -> Result<()> {
    let path = root.join(DIR).join(LOG);
    let write = || -> Result<()> {
        own_directory(root)?;
        let mut log = open_append(&path)?;
        let length = log.metadata()?.len();
        let mut lines = Vec::new();
        if length > 0 {
            // A full disk may have cut the last line short.
            lines.push(b'\n');
        }
        for record in records {
            #[cfg(windows)]
            let record = record.portable();
            serde_json::to_writer(&mut lines, &record)?;
            lines.push(b'\n');
        }
        if length + lines.len() as u64 > LIMIT {
            return Err("the log is full; move it away to start another".into());
        }
        log.write_all(&lines)?;
        compression::sync_before(&log)?;
        #[cfg(unix)]
        {
            compression::sync_before(&fs::File::open(root.join(DIR))?)?;
            // Now everything synced before is durable, too.
            fs::File::open(root)?.sync_all()?;
        }
        Ok(())
    };
    write().map_err(|error| format!("cannot record it in {path:?}: {error}").into())
}

pub(crate) fn has_log(dir: &Path) -> bool {
    present(&dir.join(DIR).join(LOG)).unwrap_or(false)
}

/// Whether the log of `above` belongs to the owner of `dir`. Anyone may write to a
/// directory such as `/tmp`, and must not decide what happens to the trees in it.
#[cfg(unix)]
pub(crate) fn same_owner(above: &Path, dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let owner = |path: &Path| path.symlink_metadata().map(|metadata| metadata.uid()).ok();
    owner(&above.join(DIR).join(LOG)) == owner(dir)
}

#[cfg(not(unix))]
pub(crate) fn same_owner(_: &Path, _: &Path) -> bool {
    true
}

/// The directories up to `depth` levels below `dir` that hold a log.
pub(crate) fn logs_below(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !is_dir || metadata_name(&entry.file_name()) {
            continue;
        }
        let path = entry.path();
        if depth > 1 {
            found.extend(logs_below(&path, depth - 1));
        }
        if has_log(&path) {
            found.push(path);
        }
    }
    found.sort_unstable();
    found
}

/// The hint, `made_with` and `saved` of an output.
pub(crate) type Deleted = (String, Option<String>, Option<String>);

/// The owner, branch and commit of a removed worktree.
pub(crate) type Removed = (PathBuf, String, Option<String>);

/// The last change of each kind to each path.
#[derive(Default)]
pub(crate) struct Changes {
    /// The size of each file that has an archive, not only a plan for one.
    pub(crate) compressed: BTreeMap<PathBuf, Option<u64>>,
    pub(crate) deleted: BTreeMap<PathBuf, Deleted>,
    pub(crate) worktrees: BTreeMap<PathBuf, Removed>,
    /// The owner of each worktree that stayed.
    pub(crate) linked: BTreeMap<PathBuf, PathBuf>,
    /// How many lines are not valid records.
    pub(crate) invalid: usize,
}

impl Changes {
    /// Read what the log of `root` says of `scope`, a path in it. Lines that are not valid
    /// records are counted on stderr and otherwise ignored.
    pub(crate) fn read(root: &Path, scope: &Path) -> Result<Self> {
        let path = root.join(DIR).join(LOG);
        let log = read_own(&path).ok_or_else(|| format!("cannot read {path:?}"))?;
        let mut changes = Self::default();
        let lines = log.split(|&byte| byte == b'\n').filter(|l| !l.is_empty());
        changes.invalid = lines.filter(|line| changes.add(line).is_none()).count();
        if changes.invalid > 0 {
            let lines = plural(changes.invalid, "invalid line", "invalid lines");
            eprintln!("warning: ignored {lines} in {path:?}");
        }
        // Every linked worktree stays: what can be done for one depends on the others.
        changes.compressed.retain(|path, _| path.starts_with(scope));
        changes.deleted.retain(|path, _| path.starts_with(scope));
        changes
            .worktrees
            .retain(|path, (owner, ..)| within(scope, path, owner));
        Ok(changes)
    }

    /// Add the record in `line`, or return `None` if it is malformed, of an
    /// unknown type, or names a path outside the root.
    fn add(&mut self, line: &[u8]) -> Option<()> {
        let inside = |path: &Path| RelativePath::try_from(path.to_owned()).is_ok();
        let checked = |path| Some(PathBuf::from(path)).filter(|path| inside(path));
        // A worktree is only looked up and printed, so it may lie elsewhere.
        let worktree = |path, owner| {
            let (path, owner) = (PathBuf::from(path), PathBuf::from(owner));
            let valid =
                (path.is_absolute() || inside(&path)) && (owner == Path::new("") || inside(&owner));
            valid.then_some((path, owner))
        };
        match serde_json::from_slice(line).ok()? {
            // The file was there, so what became of an earlier archive no longer matters.
            Record::Compressed { path } => _ = self.compressed.insert(checked(path)?, None),
            Record::Archived { path, bytes } => {
                _ = self.compressed.insert(checked(path)?, Some(bytes));
            }
            Record::Restored { path } => _ = self.compressed.remove(&checked(path)?),
            Record::Deleted {
                path,
                hint,
                made_with,
                saved,
            } => {
                let made_with = made_with.filter(|text| is_made_with(text));
                let saved = saved.filter(|name| plain(name, "._-"));
                let deleted = (
                    hint.into(),
                    made_with.map(Into::into),
                    saved.map(Into::into),
                );
                self.deleted.insert(checked(path)?, deleted);
            }
            Record::Worktree {
                path,
                owner,
                branch,
                commit,
            } => {
                let (path, owner) = worktree(path, owner)?;
                let commit = commit.filter(|id| plain(id, "")).map(Into::into);
                self.worktrees.insert(path, (owner, branch.into(), commit));
            }
            Record::LinkedWorktree { path, owner } => self.linked.extend([worktree(path, owner)?]),
        }
        Some(())
    }
}

/// Whether a worktree lies in `scope`, or its repository does, to which it belongs too.
pub(crate) fn within(scope: &Path, path: &Path, owner: &Path) -> bool {
    path.starts_with(scope) || owner.starts_with(scope)
}

/// Read a file of [`DIR`], unless it is behind a link.
fn read_own(path: &Path) -> Option<Vec<u8>> {
    is_canonical(path)
        .ok()?
        .then(|| read_regular(path, LIMIT))?
}

/// The start of the SHA-256 of `list`.
fn digest(list: &[u8]) -> String {
    let mut digest = format!("{:x}", Sha256::digest(list));
    digest.truncate(16);
    digest
}

/// Whether a list of versions is as `clean` wrote it, by its name. That of 0.3.0 has only
/// a number. This does not make it trustworthy.
pub(crate) fn is_whole(list: &Path) -> bool {
    let name = list.file_name().and_then(|name| name.to_str());
    let start = name.and_then(|name| name.split('-').next()).unwrap_or("");
    read_own(list).is_some_and(|text| start.len() < 16 || start == digest(&text))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn non_utf8_paths_survive_the_log_even_after_a_line_cut_short() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let odd = Path::new(OsStr::from_bytes(b"x\xff/\xfe"));
        let record = || Record::Compressed { path: odd.into() };
        append(&root, [record()].into_iter()).unwrap();
        let path = root.join(".buildshed/log.jsonl");
        let first = fs::read(&path).unwrap();
        fs::write(&path, &first[..first.len() - 5]).unwrap();
        append(&root, [record()].into_iter()).unwrap();
        let log = fs::read(&path).unwrap();
        let mut changes = Changes::default();
        for line in log.split(|&byte| byte == b'\n') {
            changes.add(line);
        }
        assert_eq!(changes.compressed, [(odd.to_owned(), None)].into());
    }

    #[test]
    fn a_log_above_counts_only_if_it_has_the_same_owner() {
        use std::os::unix::fs::MetadataExt;
        let temp = tempfile::tempdir().unwrap();
        let root = &temp.path().canonicalize().unwrap();
        append(root, std::iter::empty()).unwrap();
        assert!(same_owner(root, root));
        // Another user's, unless the tests run as root.
        let system = Path::new("/");
        let other = system.metadata().unwrap().uid() != root.metadata().unwrap().uid();
        assert_eq!(same_owner(root, system), !other);
    }
}
