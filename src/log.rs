//! What `clean` changes, recorded beneath the scan root, and `restore`, which
//! undoes what it can.
//!
//! ```text
//! clean    confirm ─▶ append the whole plan to .buildshed/log.jsonl, fsync ─▶ change
//! restore  read the log ─▶ compare with the disk ─▶ confirm
//!                       ─▶ unpack, record ─▶ say what is left
//! ```
//!
//! The plan is recorded before its first change, so no crash leaves a change
//! unrecorded. A record may therefore describe a change that never happened, or
//! was undone since; `restore` lets the disk decide. It records each file it
//! unpacks, so that a later archive of that name is left to its maker.
//!
//! The log travels with its tree, so it is untrusted: a changed path must lie
//! beneath the root without passing through a link, and commands are printed for
//! the user, never run.

use crate::{
    Result,
    compression::{self, eligible::Stamp, unpack::unpack},
    fs::{RelativePath, is_canonical, open_regular, present, read_regular},
    scan::{PathRecord, plural},
};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

/// The directory in a scan root that holds its log. Never scanned.
pub(crate) const DIR: &str = ".buildshed";
const LOG: &str = "log.jsonl";

/// `restore` reads the log into memory, so `clean` never lets it grow past this.
const LIMIT: u64 = 64 << 20;

/// Paths of one rebuild command listed before the rest are only counted.
const LISTED: usize = 10;

/// One change. Paths are relative to the root, except a worktree outside it.
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Record<'a> {
    Deleted {
        path: PathRecord<'a>,
        hint: Cow<'a, str>,
    },
    Compressed {
        path: PathRecord<'a>,
    },
    /// Ends an earlier `Compressed`.
    Restored {
        path: PathRecord<'a>,
    },
    Worktree {
        path: PathRecord<'a>,
        /// The repository that keeps the branch; empty for the root itself.
        owner: PathRecord<'a>,
        branch: Cow<'a, str>,
    },
}

#[cfg(windows)]
impl Record<'_> {
    /// Separate with `/`, so that the tree can be restored on another system.
    fn portable(mut self) -> Self {
        let (path, owner) = match &mut self {
            Self::Deleted { path, .. } | Self::Compressed { path } | Self::Restored { path } => {
                (path, None)
            }
            Self::Worktree { path, owner, .. } => (path, Some(owner)),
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

/// Durably append `records` to the log of `root`, creating it if needed.
///
/// # Errors
/// `clean` must not change anything if this fails.
pub(crate) fn append<'a>(root: &Path, records: impl Iterator<Item = Record<'a>>) -> Result<()> {
    let dir = root.join(DIR);
    let path = dir.join(LOG);
    let write = || -> Result<()> {
        if !present(&dir)? && is_canonical(root)? {
            fs::create_dir(&dir)?;
        }
        if !is_canonical(&dir)? {
            return Err(format!("{dir:?} is a link").into());
        }
        let ignore = dir.join(".gitignore");
        if !present(&ignore)? {
            fs::write(ignore, "*\n")?;
        }
        if present(&path)? {
            open_regular(&path)?;
        }
        let mut log = File::options().create(true).append(true).open(&path)?;
        let metadata = log.metadata()?;
        #[cfg(unix)]
        if std::os::unix::fs::MetadataExt::nlink(&metadata) != 1 {
            return Err("another file is hard-linked to it".into());
        }
        let length = metadata.len();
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
        log.sync_all()?;
        #[cfg(unix)]
        for dir in [&dir, root] {
            File::open(dir)?.sync_all()?;
        }
        Ok(())
    };
    write().map_err(|error| format!("cannot record it in {path:?}: {error}").into())
}

/// The last change of each kind to each path.
#[derive(Default)]
struct Changes {
    compressed: BTreeSet<PathBuf>,
    deleted: BTreeMap<PathBuf, String>,
    /// The owner and branch of each worktree.
    worktrees: BTreeMap<PathBuf, (PathBuf, String)>,
}

impl Changes {
    /// Add the record in `line`, or return `None` if it is malformed, of an
    /// unknown type, or names a path outside the root.
    fn add(&mut self, line: &[u8]) -> Option<()> {
        let inside = |path: &Path| RelativePath::try_from(path.to_owned()).is_ok();
        let checked = |path| Some(PathBuf::from(path)).filter(|path| inside(path));
        match serde_json::from_slice(line).ok()? {
            Record::Compressed { path } => _ = self.compressed.insert(checked(path)?),
            Record::Restored { path } => _ = self.compressed.remove(&checked(path)?),
            Record::Deleted { path, hint } => _ = self.deleted.insert(checked(path)?, hint.into()),
            Record::Worktree {
                path,
                owner,
                branch,
            } => {
                let (path, owner) = (PathBuf::from(path), PathBuf::from(owner));
                // It is only looked up and printed, so it may lie elsewhere.
                let valid = (path.is_absolute() || inside(&path))
                    && (owner == Path::new("") || inside(&owner));
                valid.then(|| self.worktrees.insert(path, (owner, branch.into())))?;
            }
        }
        Some(())
    }
}

/// What the log of a tree leaves to do, compared with the disk.
pub(crate) struct Restore {
    root: PathBuf,
    /// Files, relative to the root, that exist only as their archive.
    pub(crate) archived: Vec<PathBuf>,
    /// What is left to the user, as printed.
    left: Vec<u8>,
    /// Paths that cannot be checked, and why.
    problems: Vec<String>,
}

impl Restore {
    /// Read the log of `given`. Lines that are not valid records are counted on
    /// stderr and otherwise ignored.
    pub(crate) fn read(given: &Path) -> Result<Self> {
        let root = given
            .canonicalize()
            .map_err(|error| format!("cannot restore {given:?}: {error}"))?;
        let path = root.join(DIR).join(LOG);
        let log = Some(&path)
            .filter(|path| is_canonical(path).unwrap_or(false))
            .and_then(|path| read_regular(path, LIMIT))
            .ok_or_else(|| {
                format!("cannot read {path:?}; restore the directory that `clean` was given")
            })?;
        let mut changes = Changes::default();
        let lines = log.split(|&byte| byte == b'\n').filter(|l| !l.is_empty());
        let ignored = lines.filter(|line| changes.add(line).is_none()).count();
        if ignored > 0 {
            let lines = plural(ignored, "invalid line", "invalid lines");
            eprintln!("warning: ignored {lines} in {path:?}");
        }

        let mut problems = Vec::new();
        let mut exists = |relative: &Path| match present(&root.join(relative)) {
            Ok(present) => Some(present),
            // Nothing lies beneath a file.
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => Some(false),
            Err(error) => {
                problems.push(format!("cannot check {relative:?}: {error}"));
                None
            }
        };
        let (mut archived, mut left) = (Vec::new(), Vec::new());
        for path in changes.compressed {
            let unpacked = exists(&path);
            if unpacked.is_none() || exists(&compression::destination(&path)) != Some(true) {
                continue;
            }
            if unpacked == Some(true) {
                let advice = "and its archive both exist; delete the one you do not need";
                writeln!(left, "KEPT      {path:?} {advice}")?;
            } else {
                archived.push(path);
            }
        }
        // Commands spell the root as the user did: Git rejects `\\?\` paths.
        let shown = std::path::absolute(given)?;
        for (path, (owner, branch)) in changes.worktrees {
            if exists(&path) != Some(false) {
                continue;
            }
            // Joining an empty owner would leave a trailing separator.
            let owner = shown.join(owner).components().collect::<PathBuf>();
            let path = shown.join(path);
            let quoted = [owner.as_os_str(), path.as_os_str(), branch.as_ref()].map(quoted);
            let line = match quoted {
                [Some(owner), Some(path), Some(branch)] => {
                    format!("git -C {owner} worktree add -- {path} {branch}")
                }
                _ => format!("add {path:?} by hand, from branch {branch:?} of {owner:?}"),
            };
            writeln!(left, "WORKTREE  {line}")?;
        }
        let mut rebuild = BTreeMap::<_, Vec<_>>::new();
        for (path, hint) in changes.deleted {
            // Without its project there is nothing to rebuild, or not until the
            // worktree that held it is added again.
            let project = |path: &Path| is_canonical(path.parent()?).ok();
            if exists(&path) == Some(false) && project(&root.join(&path)) == Some(true) {
                rebuild.entry(hint).or_default().push(path);
            }
        }
        for (hint, paths) in rebuild {
            writeln!(left, "REBUILD   {hint:?}")?;
            for path in paths.iter().take(LISTED) {
                writeln!(left, "          {path:?}")?;
            }
            if paths.len() > LISTED {
                writeln!(left, "          and {} more", paths.len() - LISTED)?;
            }
        }
        Ok(Self {
            root,
            archived,
            left,
            problems,
        })
    }

    /// Unpack every archive, removing each once its file is durable, then print
    /// what is left to the user.
    ///
    /// # Errors
    /// Everything that went wrong, a line each; no problem stops the rest.
    pub(crate) fn apply(mut self, mut out: impl Write) -> Result<()> {
        for path in &self.archived {
            let removed = match extract(&compression::destination(&self.root.join(path))) {
                Ok(removed) => removed,
                Err(error) => {
                    self.problems.push(format!("{path:?}: {error}"));
                    continue;
                }
            };
            if let Err(error) = removed {
                let problem = format!("{path:?} is unpacked, but its archive stays: {error}");
                self.problems.push(problem);
            }
            // Even if its archive stays: what lies there from now on is the user's.
            let record = Record::Restored {
                path: path.as_path().into(),
            };
            if let Err(error) = append(&self.root, [record].into_iter()) {
                let problem = format!("{path:?} is unpacked, but {error}");
                self.problems.push(problem);
            }
            writeln!(out, "UNPACKED  {path:?}")?;
        }
        out.write_all(&self.left)?;
        if !self.problems.is_empty() {
            return Err(self.problems.join("\nerror: ").into());
        }
        if self.archived.is_empty() && self.left.is_empty() {
            writeln!(out, "Nothing to restore.")?;
        }
        Ok(())
    }
}

/// Unpack `archive`, then remove it. The inner error says why it stays, such as
/// that another file replaced it meanwhile.
fn extract(archive: &Path) -> Result<Result<()>> {
    let stamp = || -> Result<_> {
        if !is_canonical(archive)? {
            return Err("the archive was renamed or is behind a link".into());
        }
        Ok(Stamp::read(archive)?)
    };
    let before = stamp()?;
    let (_, complete) = unpack(archive)?;
    Ok(stamp().and_then(|now| {
        if now != before {
            return Err("it changed meanwhile".into());
        }
        if now.is_none() || !complete {
            return Err("it has links, permissions or attributes that would be lost".into());
        }
        Ok(fs::remove_file(archive)?)
    }))
}

/// `text` as one literal shell argument, unless it is not Unicode or holds
/// characters that change how a terminal shows the rest.
fn quoted(text: &OsStr) -> Option<String> {
    let text = text.to_str()?;
    let hostile =
        |c: char| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    (!text.contains(hostile)).then(|| format!("'{}'", text.replace('\'', r"'\''")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn non_utf8_paths_survive_the_log_even_after_a_line_cut_short() {
        use std::os::unix::ffi::OsStrExt;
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
        assert_eq!(changes.compressed, [odd.to_owned()].into());
    }

    #[test]
    fn a_quoted_argument_is_literal_or_refused() {
        for (text, expected) in [
            ("$(x)`y`\"\\", Some("'$(x)`y`\"\\'")),
            ("it's; rm", Some(r"'it'\''s; rm'")),
            // Combining marks and emoji selectors belong to the name.
            (
                "cafe\u{301} हि ❤\u{fe0f}",
                Some("'cafe\u{301} हि ❤\u{fe0f}'"),
            ),
            ("\u{1b}[2J", None),
            ("a\u{202e}b", None),
        ] {
            assert_eq!(quoted(text.as_ref()).as_deref(), expected);
        }
    }
}
