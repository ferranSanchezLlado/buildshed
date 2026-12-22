//! What `clean` changes, recorded beneath the scan root, and `restore`, which
//! undoes what it can.
//!
//! ```text
//! clean    confirm ─▶ append the whole plan to .buildshed/log.jsonl, fsync ─▶ change
//! restore  read the log ─▶ compare with the disk ─▶ confirm ─▶ unpack ─▶ say what is left
//! ```
//!
//! The plan is recorded before its first change, so no crash leaves a change
//! unrecorded. A record may therefore describe a change that never happened, or
//! was undone since; `restore` lets the disk decide.
//!
//! The log travels with its tree, so it is untrusted: a changed path must lie
//! beneath the root without passing through a link, and commands are printed for
//! the user, never run.

use crate::{
    Result,
    compression::{self, unpack::unpack},
    fs::{RelativePath, is_canonical, open_regular, present, read_regular},
    scan::{PathRecord, plural},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{self, File},
    io::Write,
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
pub(crate) enum Record {
    Deleted {
        #[serde(with = "native_path")]
        path: PathBuf,
        hint: String,
    },
    Compressed {
        #[serde(with = "native_path")]
        path: PathBuf,
    },
    Worktree {
        #[serde(with = "native_path")]
        path: PathBuf,
        /// The repository that keeps the branch; empty for the root itself.
        #[serde(with = "native_path")]
        owner: PathBuf,
        branch: String,
    },
}

mod native_path {
    use super::{Deserialize, Path, PathBuf, PathRecord, Serialize};

    pub(super) fn serialize<S: serde::Serializer>(path: &Path, to: S) -> Result<S::Ok, S::Error> {
        PathRecord::from(path).serialize(to)
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        from: D,
    ) -> Result<PathBuf, D::Error> {
        PathRecord::deserialize(from).map(PathBuf::from)
    }
}

/// Durably append `records` to the log of `root`, creating it if needed.
///
/// # Errors
/// The caller must not change anything if this fails.
pub(crate) fn append(root: &Path, records: impl Iterator<Item = Record>) -> Result<()> {
    let dir = root.join(DIR);
    let path = dir.join(LOG);
    let write = || -> Result<()> {
        if !present(&dir)? {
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
        let length = log.metadata()?.len();
        let mut lines = Vec::new();
        if length > 0 {
            // A full disk may have cut the last line short.
            lines.push(b'\n');
        }
        for record in records {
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
    write()
        .map_err(|error| format!("nothing changed: cannot record it in {path:?}: {error}").into())
}

/// The change recorded in `line`, unless it is malformed, of an unknown type,
/// or names a path outside the root.
fn parse(line: &[u8]) -> Option<(PathBuf, Record)> {
    let inside = |path: &PathBuf| RelativePath::try_from(path.clone()).is_ok();
    let record = serde_json::from_slice(line).ok()?;
    let (path, valid) = match &record {
        Record::Deleted { path, .. } | Record::Compressed { path } => (path, inside(path)),
        // A worktree is only looked up and printed, so it may lie elsewhere.
        Record::Worktree { path, owner, .. } => (
            path,
            (path.is_absolute() || inside(path)) && (*owner == Path::new("") || inside(owner)),
        ),
    };
    let path = valid.then(|| path.clone())?;
    Some((path, record))
}

/// What the log of a tree leaves to do, compared with the disk.
pub(crate) struct Restore {
    root: PathBuf,
    /// Files, relative to the root, that exist only as their archive.
    pub(crate) archived: Vec<PathBuf>,
    /// Missing outputs by the hint that says how to rebuild them.
    rebuild: BTreeMap<String, Vec<PathBuf>>,
    /// Commands that check out missing worktrees.
    worktrees: Vec<String>,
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
        let mut records = BTreeMap::new();
        let mut ignored = 0;
        for line in log.split(|&byte| byte == b'\n').filter(|l| !l.is_empty()) {
            match parse(line) {
                Some((path, record)) => _ = records.insert(path, record),
                None => ignored += 1,
            }
        }
        if ignored > 0 {
            let lines = plural(ignored, "invalid line", "invalid lines");
            eprintln!("warning: ignored {lines} in {path:?}");
        }

        // Commands spell the root as the user did: Git rejects `\\?\` paths.
        let shown = std::path::absolute(given)?;
        let mut restore = Self {
            root,
            archived: Vec::new(),
            rebuild: BTreeMap::new(),
            worktrees: Vec::new(),
        };
        for (relative, record) in records {
            let path = restore.root.join(&relative);
            if present(&path).unwrap_or(false) {
                continue;
            }
            match record {
                Record::Compressed { .. } => {
                    if present(&compression::destination(&path)).unwrap_or(false) {
                        restore.archived.push(relative);
                    }
                }
                Record::Deleted { hint, .. } => {
                    // Without its project there is nothing to rebuild, or not
                    // until the worktree that held it is added again.
                    if path
                        .parent()
                        .is_some_and(|dir| is_canonical(dir).unwrap_or(false))
                    {
                        restore.rebuild.entry(hint).or_default().push(relative);
                    }
                }
                Record::Worktree { owner, branch, .. } => {
                    let (owner, path) = (shown.join(owner), shown.join(relative));
                    let quoted = [owner.as_os_str(), path.as_os_str(), branch.as_ref()].map(quoted);
                    restore.worktrees.push(match quoted {
                        [Some(owner), Some(path), Some(branch)] => {
                            format!("git -C {owner} worktree add -- {path} {branch}")
                        }
                        _ => format!("add {path:?} by hand, from branch {branch:?} of {owner:?}"),
                    });
                }
            }
        }
        Ok(restore)
    }

    /// Unpack every archive, removing each once its file is durable, then print
    /// what is left to rebuild.
    ///
    /// # Errors
    /// An archive that cannot be unpacked is reported and stays; the rest go on.
    pub(crate) fn apply(&self, mut out: impl Write) -> Result<()> {
        let mut failed = 0;
        for relative in &self.archived {
            match self.unpack(relative) {
                Ok(()) => writeln!(out, "UNPACKED  {relative:?}")?,
                Err(error) => {
                    failed += 1;
                    eprintln!("error: {relative:?}: {error}");
                }
            }
        }
        for command in &self.worktrees {
            writeln!(out, "WORKTREE  {command}")?;
        }
        for (hint, paths) in &self.rebuild {
            writeln!(out, "REBUILD   {hint:?}")?;
            for path in paths.iter().take(LISTED) {
                writeln!(out, "          {path:?}")?;
            }
            if paths.len() > LISTED {
                writeln!(out, "          and {} more", paths.len() - LISTED)?;
            }
        }
        if self.archived.is_empty() && self.rebuild.is_empty() && self.worktrees.is_empty() {
            writeln!(out, "Nothing to restore.")?;
        }
        if failed > 0 {
            let files = plural(failed, "file", "files");
            return Err(format!("{files} not restored; the archives were kept").into());
        }
        Ok(())
    }

    fn unpack(&self, relative: &Path) -> Result<()> {
        let archive = compression::destination(&self.root.join(relative));
        if !is_canonical(&archive)? {
            return Err("the archive is behind a link".into());
        }
        unpack(&archive)?;
        Ok(fs::remove_file(archive)?)
    }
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
        let odd = || Path::new(OsStr::from_bytes(b"x\xff/\xfe")).to_owned();
        append(&root, [Record::Compressed { path: odd() }].into_iter()).unwrap();
        let path = root.join(".buildshed/log.jsonl");
        let first = fs::read(&path).unwrap();
        fs::write(&path, &first[..first.len() - 5]).unwrap();
        append(&root, [Record::Compressed { path: odd() }].into_iter()).unwrap();
        let log = fs::read(&path).unwrap();
        let paths: Vec<_> = log
            .split(|&byte| byte == b'\n')
            .filter_map(parse)
            .map(|(path, _)| path)
            .collect();
        assert_eq!(paths, [odd()]);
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
