//! Loose objects of a repository, packed without touching anything else in it.
//!
//! `git repack` and `git gc` follow the history from every reference. This packs exactly
//! the object files there are, so what nothing refers to is kept as well, existing packs
//! stay as they are, and a history with gaps (a shallow or partial clone) is no obstacle.
//! `git maintenance` could do the same, but names its packs so that go-git ignores them.

use super::git::{git_command, spawn};
use super::worktrees::physical_git_paths;
use crate::{Result, compression, fs::present, protection::Cutoff};
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

/// Fewer bytes than this are not worth a pack.
const WORTHWHILE: u64 = 1 << 20;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The loose objects of one repository.
pub(crate) struct Loose {
    /// None if too few to be worth a pack.
    pub(crate) objects: u64,
    /// Disk space, as most of it is lost in half-empty blocks.
    bytes: u64,
    /// Disk space of the packs.
    packed: u64,
    /// Temporary files that a killed Git left, and their size.
    pub(crate) temporary: Vec<PathBuf>,
    wasted: u64,
}

impl Loose {
    /// Bytes of all that packing deals with.
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes + self.wasted
    }
}

/// The loose objects and temporary files of the main repository at `root`, if they are
/// worth the effort, it is idle, and Git accepts it.
pub(crate) fn loose(root: &Path, cutoff: Cutoff) -> Option<Loose> {
    let git_dir = root.join(".git");
    let objects = git_dir.join("objects");
    let mut found = idle(&git_dir, cutoff)
        .ok()?
        .then(|| count(&objects).ok())??;
    // Even without a cutoff, a Git that still writes one is left alone.
    let old = |path: &PathBuf| {
        let modified = path.symlink_metadata().and_then(|file| file.modified());
        modified.is_ok_and(|time| !cutoff.is_recent(time) && !Cutoff::new(DAY).is_recent(time))
    };
    found.temporary.retain(old);
    let sizes = found.temporary.iter().map(|file| file.symlink_metadata());
    found.wasted = sizes.flatten().map(|file| file.len()).sum();
    if found.bytes < WORTHWHILE {
        (found.objects, found.bytes) = (0, 0);
    }
    if found.bytes() < WORTHWHILE {
        return None;
    }
    // Git refuses a repository that belongs to another user, and may work in a directory
    // or repository above, or in one that `root` itself is.
    let used = physical_git_paths(root, ["--show-toplevel", "--absolute-git-dir"]).ok()??;
    if used != [root, &git_dir] {
        return None;
    }
    #[cfg(unix)]
    if rustix::fs::statvfs(&git_dir).is_ok_and(|fs| fs.f_bavail * fs.f_frsize < found.bytes) {
        return None;
    }
    Some(found)
}

/// Whether the objects are the repository's own, no Git process holds a lock, and
/// neither a command nor a new object left a recent trace.
fn idle(git_dir: &Path, cutoff: Cutoff) -> io::Result<bool> {
    let objects = git_dir.join("objects");
    let shared = |dir: &Path| Ok::<_, io::Error>(!dir.symlink_metadata()?.is_dir());
    if shared(&objects)? || shared(&objects.join("pack"))? || present(&git_dir.join("commondir"))? {
        return Ok(false);
    }
    for dir in [git_dir, &objects] {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let locked = name.as_encoded_bytes().ends_with(b".lock") || name == "gc.pid";
            let metadata = entry.metadata()?;
            // Removing a worktree changes a directory in `.git`, but none of its files.
            let trace = dir == objects || metadata.is_file();
            // Another repository could own what a link leads to.
            let linked = dir == objects && metadata.is_symlink();
            if locked || linked || trace && cutoff.is_recent(metadata.modified()?) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Count the loose objects and the packs below `objects`, and find the temporary files.
fn count(objects: &Path) -> io::Result<Loose> {
    #[cfg(unix)]
    let space = |file: fs::Metadata| std::os::unix::fs::MetadataExt::blocks(&file) * 512;
    #[cfg(not(unix))]
    let space = |file: fs::Metadata| file.len();
    let (ids, mut temporary) = files(objects)?;
    let (mut bytes, mut packed) = (0, 0);
    for id in &ids {
        let (dir, name) = id.split_at(2);
        bytes += space(objects.join(dir).join(name).symlink_metadata()?);
    }
    for file in fs::read_dir(objects.join("pack"))? {
        let file = file?;
        if is_temporary(&file) {
            temporary.push(file.path());
        } else {
            packed += space(file.metadata()?);
        }
    }
    Ok(Loose {
        objects: ids.len() as u64,
        bytes,
        packed,
        temporary,
        wasted: 0,
    })
}

/// Whether `git prune` removes `file` once it is old. Git never reads one with such a name.
fn is_temporary(file: &fs::DirEntry) -> bool {
    let plain = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    let name = file.file_name();
    let name = name.as_encoded_bytes();
    name.starts_with(b"tmp_")
        && name.iter().all(plain)
        && file.file_type().is_ok_and(|kind| kind.is_file())
}

/// Pack the loose objects of `root` and remove its temporary files. Returns the bytes saved.
pub(crate) fn pack(root: &Path, before: &Loose) -> Result<u64> {
    let saved = if before.objects > 0 {
        pack_objects(root, before)?
    } else {
        0
    };
    // Last, so that they are still there should Git find the repository damaged.
    for file in &before.temporary {
        fs::remove_file(file)?;
    }
    Ok(saved + before.wasted)
}

/// Pack the loose objects of `root`, then remove their files. Returns the bytes saved.
///
/// Killed at any point, this leaves every object in a file, a pack or both. Only what was
/// packed here is removed: `git prune-packed` would also take what an alternate holds.
fn pack_objects(root: &Path, before: &Loose) -> Result<u64> {
    let objects = root.join(".git/objects");
    let (ids, _) = files(&objects)?;
    // Git must not see the pack, and drop objects for it, before it is known to be good.
    // Should this be killed, `git gc` removes what has such a name after two weeks.
    let temp = tempfile::Builder::new()
        .prefix("tmp_buildshed-")
        .tempdir_in(&objects)?;
    let name = temp.path().file_name().and_then(OsStr::to_str);
    let base = format!(".git/objects/{}/pack", name.ok_or("invalid name")?);
    let names = run(root, &["pack-objects", "-q", &base], &ids.join("\n"))?;
    // Git does not compare what it reads from an object file with the file's name.
    let indexes: Vec<_> = names.lines().map(|n| format!("{base}-{n}.idx")).collect();
    let mut verify = vec!["verify-pack", "-v"];
    verify.extend(indexes.iter().map(String::as_str));
    let listing = run(root, &verify, "")?;
    let packed: HashSet<_> = listing
        .lines()
        .filter_map(|l| l.split(' ').next())
        .collect();

    let mut published = Vec::new();
    for name in names.lines() {
        // Git looks for the index, so that comes last.
        for extension in ["pack", "rev", "idx"] {
            let file = format!("pack-{name}.{extension}");
            let from = temp.path().join(&file);
            if extension == "rev" && !present(&from)? {
                continue;
            }
            // On Windows this needs write access; there Git has done it.
            if cfg!(unix) {
                File::open(&from)?.sync_all()?;
            }
            let to = objects.join("pack").join(file);
            compression::rename(&from, &to)?;
            published.push(to);
        }
    }
    compression::sync_dirs(published.iter().map(|path| &**path))?;
    // Those of one directory follow each other.
    for ids in ids.chunk_by(|a, b| a[..2] == b[..2]) {
        let dir = objects.join(&ids[0][..2]);
        for id in ids.iter().filter(|id| packed.contains(id.as_str())) {
            match fs::remove_file(dir.join(&id[2..])) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => (),
            }
        }
        // Fails if anything else is in it.
        let _ = fs::remove_dir(dir);
    }
    let after = count(&objects)?;
    Ok((before.bytes + before.packed).saturating_sub(after.bytes + after.packed))
}

/// The names of all loose objects below `objects` and the temporary files beside them,
/// but nothing behind a link.
fn files(objects: &Path) -> io::Result<(Vec<String>, Vec<PathBuf>)> {
    let hex = |name: &str| name.bytes().all(|byte| byte.is_ascii_hexdigit());
    let (mut ids, mut temporary) = (Vec::new(), Vec::new());
    for dir in fs::read_dir(objects)? {
        let dir = dir?;
        let name = dir.file_name();
        let start = name.to_str().filter(|name| name.len() == 2 && hex(name));
        let Some(start) = start.filter(|_| dir.file_type().is_ok_and(|kind| kind.is_dir())) else {
            continue;
        };
        for object in fs::read_dir(dir.path())? {
            let file = object?;
            let name = file.file_name();
            // SHA-1 or SHA-256.
            let object = |name: &&str| matches!(name.len(), 38 | 62) && hex(name);
            if let Some(rest) = name.to_str().filter(object) {
                ids.push(format!("{start}{rest}"));
            } else if is_temporary(&file) {
                temporary.push(file.path());
            }
        }
    }
    Ok((ids, temporary))
}

/// Run a Git command that must succeed, with `input`, and return its output.
fn run(root: &Path, args: &[&str], input: &str) -> Result<String> {
    let mut child = spawn(
        git_command(root, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )?;
    // If Git stops reading, its own message says why.
    let written = child.stdin.take().expect("piped stdin");
    let written = { written }.write_all(input.as_bytes());
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git {} failed: {:?}", args[0], error.trim()).into());
    }
    written?;
    Ok(String::from_utf8(output.stdout)?)
}
