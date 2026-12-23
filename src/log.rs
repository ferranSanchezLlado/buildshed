//! What `clean` changes, recorded beneath the scan root, and `restore`, which
//! undoes what it can.
//!
//! ```text
//! clean    confirm ─▶ list installed versions in .buildshed/saved/, fsync
//!                  ─▶ append the whole plan to .buildshed/log.jsonl, fsync ─▶ change
//!          each batch of archives durable ─▶ append their sizes, fsync ─▶ remove the files
//! restore  read the log ─▶ compare with the disk ─▶ confirm
//!                       ─▶ unpack, record ─▶ say what is left
//! ```
//!
//! The plan is recorded before its first change, so no crash leaves a change
//! unrecorded. A record may therefore describe a change that never happened, or
//! was undone since; `restore` lets the disk decide. It records each archive
//! it replaced by its file, so that a later one of that name is left to its maker.
//!
//! `clean` also records the linked worktrees that stay: once the tree has moved,
//! only the log knows which repository each belongs to.
//!
//! `restore DIR` reads the log of DIR, or else the nearest above it, and then only what
//! that says of DIR. It names other logs that have something left there: all above, and
//! those a few levels below, since a full walk could take longer than the rest.
//!
//! The log travels with its tree, so it is untrusted: a changed path must lie
//! beneath the root without passing through a link, and commands are printed for
//! the user, never run.

use crate::{
    Result,
    compression::{
        self,
        eligible::Stamp,
        unpack::{decode, test},
    },
    fs::{RelativePath, is_canonical, open_append, present, read_regular},
    protection::metadata_name,
    rules::versions::{is_made_with, plain},
    scan::{PathRecord, plural},
    vcs::{git, worktrees::disconnected},
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize, de::IgnoredAny};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

/// The directory in a scan root that holds its log. Never scanned.
pub(crate) const DIR: &str = ".buildshed";
const LOG: &str = "log.jsonl";
/// Lists of installed versions, all in one directory within [`DIR`].
const SAVED: &str = "saved";

/// `restore` reads the log into memory, so `clean` never lets it grow past this.
const LIMIT: u64 = 64 << 20;

/// `restore` looks for other logs this many levels below, enough for `client/project/sub`.
const DEPTH: usize = 3;

/// Archives unpacked at once. Each may need 128 MiB of memory.
const BATCH: usize = 16;

/// Caches that their tool makes again when it next runs, so that nobody has to.
const AUTOMATIC: &[&str] = &[
    "__pycache__",
    ".mypy_cache",
    ".parcel-cache",
    ".pytest_cache",
    ".ruff_cache",
    ".vite",
    "bootsnap",
];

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
    let ignore = dir.join(".gitignore");
    if !present(&ignore)? {
        fs::write(ignore, "*\n")?;
    }
    Ok(dir)
}

/// Durably write `list`, the versions installed in `output`, to a new file of
/// `root`, and return its name: plain ASCII, whatever the output is called.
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
        let mut number = 1;
        let (name, mut file) = loop {
            let name = format!("{number}-{stem}.{extension}");
            match fs::File::create_new(dir.join(&name)) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
                file => break (name, file?),
            }
        };
        file.write_all(list)?;
        file.sync_all()?;
        #[cfg(unix)]
        fs::File::open(&dir)?.sync_all()?;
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
        log.sync_all()?;
        #[cfg(unix)]
        for dir in [&root.join(DIR), root] {
            fs::File::open(dir)?.sync_all()?;
        }
        Ok(())
    };
    write().map_err(|error| format!("cannot record it in {path:?}: {error}").into())
}

fn has_log(dir: &Path) -> bool {
    present(&dir.join(DIR).join(LOG)).unwrap_or(false)
}

/// Whether the log of `above` belongs to the owner of `dir`. Anyone may write to a
/// directory such as `/tmp`, and must not decide what happens to the trees in it.
#[cfg(unix)]
fn same_owner(above: &Path, dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let owner = |path: &Path| path.symlink_metadata().map(|metadata| metadata.uid()).ok();
    owner(&above.join(DIR).join(LOG)) == owner(dir)
}

#[cfg(not(unix))]
fn same_owner(_: &Path, _: &Path) -> bool {
    true
}

/// The directories up to `depth` levels below `dir` that hold a log.
fn logs_below(dir: &Path, depth: usize) -> Vec<PathBuf> {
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

/// The last change of each kind to each path.
#[derive(Default)]
struct Changes {
    /// The size of each file that has an archive, not only a plan for one.
    compressed: BTreeMap<PathBuf, Option<u64>>,
    /// The hint, `made_with` and `saved` of each output.
    deleted: BTreeMap<PathBuf, (String, Option<String>, Option<String>)>,
    /// The owner, branch and commit of each worktree.
    worktrees: BTreeMap<PathBuf, (PathBuf, String, Option<String>)>,
    /// The owner of each worktree that stayed.
    linked: BTreeMap<PathBuf, PathBuf>,
}

impl Changes {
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

    /// Keep only what lies in `scope`, but every linked worktree: what can be done for
    /// one depends on the others.
    fn restrict(&mut self, scope: &Path) {
        self.compressed.retain(|path, _| path.starts_with(scope));
        self.deleted.retain(|path, _| path.starts_with(scope));
        self.worktrees
            .retain(|path, (owner, ..)| within(scope, path, owner));
    }
}

/// Whether a worktree lies in `scope`, or its repository does, to which it belongs too.
fn within(scope: &Path, path: &Path, owner: &Path) -> bool {
    path.starts_with(scope) || owner.starts_with(scope)
}

/// What the log of a tree leaves to do, compared with the disk.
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
}

impl Restore {
    /// Read what the log of `given`, or else the nearest above it, says of `given`,
    /// and look for other logs.
    pub(crate) fn read(given: &Path) -> Result<Self> {
        let dir = given
            .canonicalize()
            .map_err(|error| format!("cannot restore {given:?}: {error}"))?;
        let below = logs_below(&dir, DEPTH);
        let mut above = dir.ancestors().filter(|dir| has_log(dir));
        let Some(root) = above.next() else {
            let mut error = format!("no log of `clean` in {dir:?} or above it");
            if !below.is_empty() {
                error += &format!("; restore these one by one: {below:?}");
            }
            return Err(error.into());
        };
        if root != dir {
            if !same_owner(root, &dir) {
                let error = format!("the log in {root:?} belongs to another user than {dir:?}");
                return Err((error + "; to trust it, restore that directory").into());
            }
            eprintln!("Using the log in {root:?}, only for {dir:?}");
        }
        let mut restore = Self::load(root, &dir, given)?;
        let above = above.filter(|root| same_owner(root, &dir));
        let above = above.map(|root| (root, &*dir, "also covers this directory"));
        let below = below.iter().map(|dir| (&**dir, &**dir, "has its own log"));
        for (root, dir, why) in above.chain(below) {
            // One that cannot be read may have something left, too.
            if Self::load(root, dir, dir).is_ok_and(|other| other.is_done()) {
                continue;
            }
            let line = match quoted(root.as_os_str()) {
                Some(root) => format!("buildshed restore {root}"),
                None => format!("restore {root:?} by hand"),
            };
            writeln!(restore.others, "OTHER LOG {line}  [{why}]")?;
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

    /// Read what the log of `root` says of `dir`, which the user spells as `given`. Lines
    /// that are not valid records are counted on stderr and otherwise ignored.
    fn load(root: &Path, dir: &Path, given: &Path) -> Result<Self> {
        let path = root.join(DIR).join(LOG);
        let log = read_own(&path).ok_or_else(|| format!("cannot read {path:?}"))?;
        let mut changes = Changes::default();
        let lines = log.split(|&byte| byte == b'\n').filter(|l| !l.is_empty());
        let ignored = lines.filter(|line| changes.add(line).is_none()).count();
        if ignored > 0 {
            let lines = plural(ignored, "invalid line", "invalid lines");
            eprintln!("warning: ignored {lines} in {path:?}");
        }
        let scope = dir.strip_prefix(root)?;
        changes.restrict(scope);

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
        let (mut archived, mut lost, mut left) = (Vec::new(), Vec::new(), Vec::new());
        let mut archives = BTreeMap::new();
        for (path, bytes) in changes.compressed {
            if exists(&path).is_none() {
                continue;
            }
            // Not a directory of that name, or a link that leads nowhere.
            let unpacked = root.join(&path).is_file();
            match exists(&compression::destination(&path)) {
                Some(true) => {}
                Some(false) if !unpacked && bytes.is_some() => {
                    lost.push(("MISSING", path, "neither the file nor its archive is there"));
                    continue;
                }
                _ => continue,
            }
            if unpacked {
                let advice = "and its archive both exist; delete the one you do not need";
                writeln!(left, "KEPT      {path:?} {advice}")?;
            } else {
                archived.push(path.clone());
            }
            archives.insert(path, bytes);
        }
        // Commands spell the root as the user did: Git rejects `\\?\` paths.
        let shown = std::path::absolute(given)?;
        let is_root = |dir: &&Path| dir.canonicalize().is_ok_and(|dir| dir == root);
        // Not above `given` if that is a link into the tree.
        let shown = shown.ancestors().find(is_root).unwrap_or(root);
        // Joining an empty owner would leave a trailing separator.
        let shown_owner = |owner: &Path| shown.join(owner).components().collect::<PathBuf>();
        for (path, (owner, branch, commit)) in changes.worktrees {
            if exists(&path) != Some(false) {
                continue;
            }
            // Only of use if the branch has moved since, or is gone.
            let moved = commit.filter(|commit| {
                let reference = format!("refs/heads/{branch}");
                let args = ["rev-parse", "--verify", "--quiet"];
                let now = git(&root.join(&owner), &args, Some(reference.as_ref()));
                now.map_or(true, |now| now.stdout.trim_ascii() != commit.as_bytes())
            });
            let (owner, path) = (shown_owner(&owner), shown.join(path));
            let quoted = [owner.as_os_str(), path.as_os_str(), branch.as_ref()].map(quoted);
            let line = match quoted {
                [Some(owner), Some(path), Some(branch)] => {
                    format!("git -C {owner} worktree add -- {path} {branch}")
                }
                _ => format!("add {path:?} by hand, from branch {branch:?} of {owner:?}"),
            };
            writeln!(left, "WORKTREE  {line}")?;
            if let Some(commit) = moved {
                writeln!(left, "          the branch was at {commit}")?;
            }
        }
        let linked = changes.linked.into_iter().map(|(path, owner)| {
            let broken = disconnected(&root.join(&owner), &root.join(&path));
            (path, owner, broken)
        });
        let linked = Vec::from_iter(linked);
        for (path, owner, broken) in &linked {
            // A repair takes every worktree that the links of the owner lead to, so while
            // one leads to another tree, none is repaired.
            let shared = || {
                linked
                    .iter()
                    .any(|(_, o, broken)| o == owner && broken.is_none())
            };
            if *broken != Some(true) || !within(scope, path, owner) || shared() {
                continue;
            }
            let (owner, path) = (shown_owner(owner), shown.join(path));
            match [&owner, &path].map(|path| quoted(path.as_os_str())) {
                [Some(owner), Some(path)] => {
                    writeln!(left, "WORKTREE  git -C {owner} worktree repair {path}")?;
                }
                _ => writeln!(left, "WORKTREE  repair {path:?} of {owner:?} by hand")?,
            }
        }
        let (mut lists, mut automatic) = (0, 0);
        // By project: the outputs of one that lies in another do not come between.
        let mut deleted = changes.deleted.into_iter().collect::<Vec<_>>();
        deleted.sort_by(|(a, _), (b, _)| a.parent().cmp(&b.parent()));
        for (path, (hint, made_with, saved)) in deleted {
            if exists(&path) != Some(false) {
                continue;
            }
            let mut list = saved.map(|name| Path::new(DIR).join(SAVED).join(name));
            lists += usize::from(list.is_some());
            if let Some(damaged) = list.take_if(|list| !is_whole(&root.join(list))) {
                let there = exists(&damaged) == Some(true);
                let label = if there { "DAMAGED" } else { "MISSING" };
                lost.push((label, damaged, "cannot use this list of versions"));
            }
            // Without its project there is nothing to rebuild, or not until the
            // worktree that held it is added again.
            let project = |path: &Path| is_canonical(path.parent()?).ok();
            if project(&root.join(&path)) != Some(true) {
                continue;
            }
            let name = path.file_name().and_then(OsStr::to_str);
            if name.is_some_and(|name| AUTOMATIC.contains(&name)) {
                automatic += 1;
                continue;
            }
            let commands = list.as_deref().and_then(|list| {
                reinstall(&shown.join(&path), &shown.join(list), made_with.as_deref())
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
        Ok(Self {
            root: root.to_owned(),
            archives,
            archived,
            lost,
            lists,
            left,
            others: Vec::new(),
            problems,
            automatic,
        })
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
            if let Err(error) = append(&self.root, restored.into_iter()) {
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
                test(&archive, **bytes)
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

/// Read a file of [`DIR`], unless it is behind a link.
fn read_own(path: &Path) -> Option<Vec<u8>> {
    is_canonical(path)
        .ok()?
        .then(|| read_regular(path, LIMIT))?
}

/// Whether a list of versions looks whole: it parses, or starts and ends as `clean`
/// writes it. This does not make it trustworthy.
fn is_whole(list: &Path) -> bool {
    read_own(list).is_some_and(|text| {
        if list.extension() == Some("json".as_ref()) {
            serde_json::from_slice::<IgnoredAny>(&text).is_ok()
        } else {
            text.starts_with(b"# Python") && text.ends_with(b"\n")
        }
    })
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
    let (file, complete) = decode(archive, bytes)?;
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

/// The commands that install the versions in `list` as `output` again. `None` if a
/// path cannot be quoted, a lockfile would be overwritten, or for tox and nox, which
/// use only an environment that they made.
fn reinstall(output: &Path, list: &Path, made_with: Option<&str>) -> Option<[String; 2]> {
    let project = output.parent()?;
    let quoted = |path: &Path| quoted(path.as_os_str());
    let (list_path, list) = (list, quoted(list)?);
    if list_path.extension()? == "json" {
        let lock = project.join("package-lock.json");
        // Not `npm ci`: npm's record lacks the optional packages of other platforms.
        return (!present(&lock).ok()?).then_some([
            format!("cp {list} {}", quoted(&lock)?),
            format!(
                "npm --prefix {} install --package-lock=true",
                quoted(project)?
            ),
        ]);
    }
    if matches!(project.file_name()?.to_str()?, ".tox" | ".nox") {
        return None;
    }
    let version = made_with?.strip_prefix("Python ")?;
    let minor = version.split('.').take(2).collect::<Vec<_>>().join(".");
    let (python, installed) = if cfg!(windows) {
        (format!("py -{minor}"), r"Scripts\python.exe")
    } else {
        (format!("python{minor}"), "bin/python")
    };
    // PowerShell runs a quoted program only after `&`.
    let call = if cfg!(windows) { "& " } else { "" };
    let (output, installed) = (quoted(output)?, quoted(&output.join(installed))?);
    Some([
        format!("{python} -m venv {output}"),
        // The list is complete, and may hold what a resolver would refuse.
        format!("{call}{installed} -m pip install --no-deps -r {list}"),
    ])
}

/// `text` as one literal argument for the shell of this system: PowerShell on Windows.
fn quoted(text: &OsStr) -> Option<String> {
    quote(text.to_str()?, cfg!(windows))
}

/// [`quoted`], unless `text` holds characters that change how a terminal shows the
/// rest. For PowerShell also none that it takes for an apostrophe, or a `"`, which old
/// versions pass on such that the program sees several arguments.
fn quote(text: &str, powershell: bool) -> Option<String> {
    let hostile = |c: char| {
        c.is_control()
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            || powershell && matches!(c, '\u{2018}'..='\u{201b}' | '"')
    };
    let apostrophe = if powershell { "''" } else { r"'\''" };
    (!text.contains(hostile)).then(|| format!("'{}'", text.replace('\'', apostrophe)))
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
        assert_eq!(changes.compressed, [(odd.to_owned(), None)].into());
    }

    #[cfg(unix)]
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
        append(&temp.path().canonicalize().unwrap(), [record].into_iter()).unwrap();
        let mut out = Vec::new();
        let restore = Restore::read(temp.path()).unwrap();
        assert!(restore.finish(&mut out).is_err());
        assert_eq!(out, b"MISSING   \"a\"\n");
    }

    #[test]
    fn a_quoted_argument_is_literal_or_refused() {
        // Combining marks and emoji selectors belong to the name.
        let marks = Some("'cafe\u{301} हि ❤\u{fe0f}'");
        for (text, sh, powershell) in [
            ("$(x)`y`\\", Some("'$(x)`y`\\'"), Some("'$(x)`y`\\'")),
            ("it's; rm", Some(r"'it'\''s; rm'"), Some("'it''s; rm'")),
            ("it’s; rm", Some("'it’s; rm'"), None),
            ("a\" \"b", Some("'a\" \"b'"), None),
            ("cafe\u{301} हि ❤\u{fe0f}", marks, marks),
            ("\u{1b}[2J", None, None),
            ("a\u{202e}b", None, None),
        ] {
            assert_eq!(quote(text, false).as_deref(), sh);
            assert_eq!(quote(text, true).as_deref(), powershell);
        }
    }
}
