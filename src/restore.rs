//! `restore`, which undoes what it can of what the [`log`] says that `clean` changed: it
//! compares that with the disk, confirms, unpacks, and says what is left. The log is
//! untrusted, so commands are printed for the user, never run. Each archive that was
//! replaced by its file is recorded, so that a later one of that name is left to its maker.
//!
//! `restore DIR` reads the log of DIR, or else the nearest above it, and then only what
//! that says of DIR. It names other logs that have something left there: all above, and
//! those a few levels below, since a full walk could take longer than the rest.

use crate::{
    Result,
    compression::{self, eligible::Stamp, unpack},
    fs::{is_canonical, present},
    log::{self, Changes, Deleted, Record, Removed},
    rules::AUTOMATIC,
    scan::plural,
    shell,
    vcs::{git, worktrees},
};
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

/// `restore` looks for other logs this many levels below, enough for `client/project/sub`.
const DEPTH: usize = 3;

/// Archives unpacked at once. Each may need 128 MiB of memory.
const BATCH: usize = 16;

/// `owner` in `root`, without a trailing separator if it is empty.
fn join(root: &Path, owner: &Path) -> PathBuf {
    root.join(owner).components().collect()
}

/// What the log of a tree leaves to do, compared with the disk.
#[derive(Default)]
pub(crate) struct Restore {
    /// Where the log lies.
    root: PathBuf,
    /// The files, relative to the root, that have an archive, and their sizes, if recorded.
    archives: BTreeMap<PathBuf, Option<u64>>,
    /// Those of them that exist only as their archive.
    pub(crate) archived: Vec<PathBuf>,
    /// The label and path of what cannot be restored, and why.
    lost: Vec<(&'static str, PathBuf, &'static str)>,
    /// How many outputs that are gone have a list of versions.
    lists: usize,
    /// What is left to the user, as printed.
    left: Vec<u8>,
    /// Other logs with something left to do, as printed.
    others: Vec<u8>,
    /// Paths that cannot be checked, and why.
    problems: Vec<String>,
    /// How many outputs of [`AUTOMATIC`] names are gone.
    automatic: usize,
    /// How many lines of the log say nothing.
    invalid: usize,
}

impl Restore {
    /// Read what the log of `given`, or else the nearest above it, says of `given`,
    /// and look for other logs.
    pub(crate) fn read(given: &Path) -> Result<Self> {
        let dir = given
            .canonicalize()
            .map_err(|error| format!("cannot restore {given:?}: {error}"))?;
        let below = log::logs_below(&dir, DEPTH);
        let mut above = dir.ancestors().filter(|dir| log::has_log(dir));
        let Some(root) = above.next() else {
            let mut error = format!("no log of `clean` in {dir:?} or above it");
            if !below.is_empty() {
                error += &format!("; restore these one by one: {below:?}");
            }
            return Err(error.into());
        };
        if root != dir {
            if !log::same_owner(root, &dir) {
                let error = format!("the log in {root:?} belongs to another user than {dir:?}");
                return Err((error + "; to trust it, restore that directory").into());
            }
            eprintln!("Using the log in {root:?}, only for {dir:?}");
        }
        let mut restore = Self::load(root, &dir, given)?;
        let above = above.filter(|root| log::same_owner(root, &dir));
        let above = above.map(|root| (root, &*dir, "also covers this directory"));
        let below = below.iter().map(|dir| (&**dir, &**dir, "has its own log"));
        for (root, dir, why) in above.chain(below) {
            // One that cannot be read may have something left, too.
            if Self::load(root, dir, dir).is_ok_and(|other| other.is_done()) {
                continue;
            }
            let command = shell::restore(root);
            writeln!(restore.others, "OTHER LOG {command}  [{why}]")?;
        }
        // Only now, as this leaves nothing to do in another log.
        if restore.automatic > 0 {
            let caches = plural(restore.automatic, "cache comes", "caches come");
            writeln!(restore.left, "{caches} back when next used")?;
        }
        Ok(restore)
    }

    /// Whether nothing is left to do.
    fn is_done(&self) -> bool {
        self.archived.is_empty()
            && self.lost.is_empty()
            && self.left.is_empty()
            && self.problems.is_empty()
    }

    /// Read what the log of `root` says of `dir`, which the user spells as `given`.
    fn load(root: &Path, dir: &Path, given: &Path) -> Result<Self> {
        let scope = dir.strip_prefix(root)?;
        let changes = Changes::read(root, scope)?;

        let mut restore = Self {
            root: root.to_owned(),
            invalid: changes.invalid,
            ..Self::default()
        };
        restore.read_archives(changes.compressed)?;
        // Commands spell the root as the user did: Git rejects `\\?\` paths.
        let shown = std::path::absolute(given)?;
        let is_root = |dir: &&Path| dir.canonicalize().is_ok_and(|dir| dir == root);
        // Not above `given` if that is a link into the tree.
        let shown = shown.ancestors().find(is_root).unwrap_or(root);
        restore.read_worktrees(changes.worktrees, shown)?;
        restore.read_linked(&changes.linked, scope, shown)?;
        restore.read_outputs(changes.deleted, shown)?;
        Ok(restore)
    }

    /// Whether `relative` exists, or `None` if that cannot be checked.
    fn exists(&mut self, relative: &Path) -> Option<bool> {
        match present(&self.root.join(relative)) {
            Ok(present) => Some(present),
            // Nothing lies beneath a file.
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => Some(false),
            Err(error) => {
                let problem = format!("cannot check {relative:?}: {error}");
                self.problems.push(problem);
                None
            }
        }
    }

    fn read_archives(&mut self, compressed: BTreeMap<PathBuf, Option<u64>>) -> Result<()> {
        for (path, bytes) in compressed {
            let Some(present) = self.exists(&path) else {
                continue;
            };
            // Not a directory of that name, or a link that leads nowhere.
            let unpacked = self.root.join(&path).is_file();
            match self.exists(&compression::destination(&path)) {
                Some(true) if unpacked => {
                    let advice = "and its archive both exist; delete the one you do not need";
                    writeln!(self.left, "KEPT      {path:?} {advice}")?;
                    self.archives.insert(path, bytes);
                }
                Some(true) => {
                    if present {
                        let why = "something else has this name, so its archive cannot be unpacked";
                        self.lost.push(("BLOCKED", path.clone(), why));
                    } else {
                        self.archived.push(path.clone());
                    }
                    self.archives.insert(path, bytes);
                }
                Some(false) if !unpacked && bytes.is_some() => {
                    let why = "neither the file nor its archive is there";
                    self.lost.push(("MISSING", path, why));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn read_worktrees(&mut self, removed: BTreeMap<PathBuf, Removed>, shown: &Path) -> Result<()> {
        for (path, (owner, branch, commit)) in removed {
            if self.exists(&path) != Some(false) {
                continue;
            }
            let command = shell::add_worktree(&join(shown, &owner), &shown.join(path), &branch);
            writeln!(self.left, "WORKTREE  {command}")?;
            // Only of use if the branch has moved since, or is gone.
            let moved = commit.filter(|commit| {
                let reference = format!("refs/heads/{branch}");
                let args = ["rev-parse", "--verify", "--quiet"];
                let now = git(&self.root.join(&owner), &args, Some(reference.as_ref()));
                now.map_or(true, |now| now.stdout.trim_ascii() != commit.as_bytes())
            });
            if let Some(commit) = moved {
                writeln!(self.left, "          the branch was at {commit}")?;
            }
        }
        Ok(())
    }

    /// A repair takes every worktree that the links of its owner lead to, so while one
    /// leads to another tree, none is repaired.
    fn read_linked(
        &mut self,
        linked: &BTreeMap<PathBuf, PathBuf>,
        scope: &Path,
        shown: &Path,
    ) -> Result<()> {
        let (mut broken, mut shared) = (Vec::new(), BTreeSet::new());
        for (path, owner) in linked {
            match worktrees::disconnected(&self.root.join(owner), &self.root.join(path)) {
                Some(true) if log::within(scope, path, owner) => broken.push((path, owner)),
                Some(_) => {}
                None => _ = shared.insert(owner),
            }
        }
        for (path, owner) in broken {
            if !shared.contains(owner) && worktrees::can_repair(&self.root.join(owner)) {
                let command = shell::repair_worktree(&join(shown, owner), &shown.join(path));
                writeln!(self.left, "WORKTREE  {command}")?;
            }
        }
        Ok(())
    }

    fn read_outputs(&mut self, deleted: BTreeMap<PathBuf, Deleted>, shown: &Path) -> Result<()> {
        // By project: the outputs of one that lies in another do not come between.
        let mut deleted = Vec::from_iter(deleted);
        deleted.sort_by(|(a, _), (b, _)| a.parent().cmp(&b.parent()));
        for (path, (hint, made_with, saved)) in deleted {
            if self.exists(&path) != Some(false) {
                continue;
            }
            let mut list = saved.map(|name| Path::new(log::DIR).join(log::SAVED).join(name));
            self.lists += usize::from(list.is_some());
            if let Some(damaged) = list.take_if(|list| !log::is_whole(&self.root.join(list))) {
                let there = self.exists(&damaged) == Some(true);
                let label = if there { "DAMAGED" } else { "MISSING" };
                let why = "cannot use this list of versions";
                self.lost.push((label, damaged, why));
            }
            // Without its project there is nothing to rebuild, or not until the
            // worktree that held it is added again.
            let project = |path: &Path| is_canonical(path.parent()?).ok();
            if project(&self.root.join(&path)) != Some(true) {
                continue;
            }
            let name = path.file_name().and_then(OsStr::to_str);
            if name.is_some_and(|name| AUTOMATIC.contains(&name)) {
                self.automatic += 1;
                continue;
            }
            let left = &mut self.left;
            let commands = list.as_deref().and_then(|list| {
                shell::reinstall(&shown.join(&path), &shown.join(list), made_with.as_deref())
            });
            if let Some(commands) = commands {
                writeln!(left, "REINSTALL {path:?}  [the versions it had]")?;
                for command in commands {
                    writeln!(left, "          {command}")?;
                }
                continue;
            }
            write!(left, "REBUILD   {path:?}  {hint:?}")?;
            if let Some(made_with) = made_with {
                write!(left, "  [last made with {made_with}]")?;
            }
            if let Some(list) = list {
                write!(left, "  [had the versions in {list:?}]")?;
            }
            writeln!(left)?;
        }
        Ok(())
    }

    /// Unpack the archives batch by batch, removing each once its file is durable, then print
    /// what is left to the user.
    ///
    /// # Errors
    /// Everything that went wrong, a line each; no problem stops the rest.
    pub(crate) fn apply(mut self, mut out: impl Write) -> Result<()> {
        for batch in self.archived.chunks(BATCH) {
            let extracted = batch.par_iter().map(|path| {
                let archive = compression::destination(&self.root.join(path));
                extract(&archive, self.archives[path]).map(|unpacked| (path, archive, unpacked))
            });
            let mut unpacked = Vec::new();
            for (path, result) in batch.iter().zip(extracted.collect::<Vec<_>>()) {
                match result {
                    Ok(file) => unpacked.push(file),
                    Err(error) => self.problems.push(format!("{path:?}: {error}")),
                }
            }
            let synced = compression::sync_dirs(unpacked.iter().map(|(_, archive, _)| &**archive));
            let mut restored = Vec::new();
            for (path, archive, unpacked) in &unpacked {
                let removed = match &synced {
                    Ok(()) => remove(archive, unpacked),
                    Err(error) => Err(error.to_string().into()),
                };
                match removed {
                    Ok(()) => restored.push(Record::Restored {
                        path: path.as_path().into(),
                    }),
                    Err(error) => self.problems.push(format!(
                        "{path:?} is unpacked, but its archive stays: {error}"
                    )),
                }
            }
            if let Err(error) = log::append(&self.root, restored.into_iter()) {
                let problem = format!("unpacked files are not recorded: {error}");
                self.problems.push(problem);
            }
            for (path, ..) in &unpacked {
                writeln!(out, "UNPACKED  {path:?}")?;
            }
        }
        if self.is_done() && self.others.is_empty() {
            writeln!(out, "Nothing to restore.")?;
        }
        self.finish(out)
    }

    /// Unpack every archive without keeping the result, and change nothing.
    ///
    /// # Errors
    /// Everything that is damaged or missing, or that cannot be read.
    pub(crate) fn check(mut self, mut out: impl Write) -> Result<()> {
        for batch in Vec::from_iter(&self.archives).chunks(BATCH) {
            let tested = batch.par_iter().map(|(path, bytes)| -> Result<()> {
                let archive = compression::destination(&self.root.join(path));
                archive_stamp(&archive)?;
                unpack::test(&archive, **bytes)
            });
            for ((path, _), result) in batch.iter().zip(tested.collect::<Vec<_>>()) {
                match result {
                    Ok(()) => writeln!(out, "OK        {path:?}")?,
                    Err(error) => {
                        writeln!(out, "DAMAGED   {path:?}")?;
                        self.problems.push(format!("{path:?}: {error}"));
                    }
                }
            }
        }
        self.left.clear();
        if self.invalid > 0 {
            let lines = plural(self.invalid, "line", "lines");
            let problem = format!("the log is damaged: {lines} cannot be read, so not checked");
            self.problems.push(problem);
        }
        if self.problems.is_empty() && self.lost.is_empty() {
            let archives = plural(self.archives.len(), "archive", "archives");
            let lists = plural(self.lists, "list of versions", "lists of versions");
            writeln!(out, "Checked {archives} and {lists}, nothing wrong.")?;
        }
        self.finish(out)
    }

    /// Print what is lost or left to the user.
    ///
    /// # Errors
    /// Everything that is lost or went wrong, a line each.
    pub(crate) fn finish(mut self, mut out: impl Write) -> Result<()> {
        for (label, path, why) in &self.lost {
            writeln!(out, "{label}   {path:?}")?;
            self.problems.push(format!("{path:?}: {why}"));
        }
        out.write_all(&self.left)?;
        out.write_all(&self.others)?;
        if !self.problems.is_empty() {
            return Err(self.problems.join("\nerror: ").into());
        }
        Ok(())
    }
}

/// The stamp of an archive before it was unpacked, its file, and whether that has all
/// of its metadata.
type Unpacked = (Option<Stamp>, PathBuf, bool);

fn archive_stamp(archive: &Path) -> Result<Option<Stamp>> {
    if !is_canonical(archive)? {
        return Err("the archive was renamed or is behind a link".into());
    }
    Ok(Stamp::read(archive)?)
}

fn extract(archive: &Path, bytes: Option<u64>) -> Result<Unpacked> {
    let before = archive_stamp(archive)?;
    let (file, complete) = unpack::decode(archive, bytes)?;
    Ok((before, file, complete))
}

/// Remove an archive whose file is durable, unless that has gone, another replaced
/// the archive meanwhile, or it is more than its contents.
fn remove(archive: &Path, (before, file, complete): &Unpacked) -> Result<()> {
    let now = archive_stamp(archive)?;
    if now != *before {
        return Err("it changed meanwhile".into());
    }
    if now.is_none() || !complete {
        return Err("it has links, permissions or attributes that would be lost".into());
    }
    if !file.symlink_metadata().is_ok_and(|file| file.is_file()) {
        return Err("the file went meanwhile".into());
    }
    Ok(fs::remove_file(archive)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archive_stays_if_its_file_goes_while_others_are_unpacked() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let archive = root.join("a.zst");
        fs::write(&archive, zstd::encode_all(&b"data"[..], 1).unwrap()).unwrap();
        let unpacked = extract(&archive, None).unwrap();
        fs::remove_file(root.join("a")).unwrap();
        assert!(remove(&archive, &unpacked).is_err() && archive.exists());
        let unpacked = extract(&archive, None).unwrap();
        remove(&archive, &unpacked).unwrap();
        assert!(!archive.exists() && root.join("a").exists());
    }

    #[test]
    fn a_loss_is_an_error_even_if_nothing_is_unpacked() {
        let temp = tempfile::tempdir().unwrap();
        let path = Path::new("a").into();
        let record = Record::Archived { path, bytes: 1 };
        log::append(&temp.path().canonicalize().unwrap(), [record].into_iter()).unwrap();
        let mut out = Vec::new();
        let restore = Restore::read(temp.path()).unwrap();
        assert!(restore.finish(&mut out).is_err());
        assert_eq!(out, b"MISSING   \"a\"\n");
    }
}
