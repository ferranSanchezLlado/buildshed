//! Loose objects of a repository, packed without touching anything else in it.
//!
//! `git repack` and `git gc` follow the history from every reference. This packs exactly
//! the object files there are, so what nothing refers to is kept as well, existing packs
//! stay as they are, and a history with gaps (a shallow or partial clone) is no obstacle.
//! `git maintenance` could do the same, but names its packs so that go-git ignores them.

use super::git::{git, git_command, spawn};
use crate::{Result, fs::present, protection::Cutoff};
use std::{fs, io, io::Write, path::Path, process::Stdio};

/// Fewer bytes than this are not worth a pack.
const WORTHWHILE: u64 = 1 << 20;

/// The loose objects of one repository.
#[derive(Clone, Copy)]
pub(crate) struct Loose {
    pub(crate) objects: u64,
    /// Disk space, as most of it is lost in half-empty blocks.
    pub(crate) bytes: u64,
    /// Disk space of the packs.
    packed: u64,
}

/// The loose objects of the main repository at `root`, if they are worth packing, it is
/// idle, and Git accepts it.
pub(crate) fn loose(root: &Path, cutoff: Cutoff) -> Option<Loose> {
    let git_dir = root.join(".git");
    let found = idle(&git_dir, cutoff).ok()?.then(|| count(root))??;
    #[cfg(unix)]
    if rustix::fs::statvfs(&git_dir).is_ok_and(|fs| fs.f_bavail * fs.f_frsize < found.bytes) {
        return None;
    }
    (found.bytes >= WORTHWHILE).then_some(found)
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
            if locked || trace && cutoff.is_recent(metadata.modified()?) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Ask Git, which also refuses a repository that is damaged or belongs to another user.
fn count(root: &Path) -> Option<Loose> {
    let output = git(root, &["count-objects", "-v"], None).ok()?;
    let text = std::str::from_utf8(&output.stdout).ok()?;
    let number = |name| {
        let line = text.lines().find_map(|line| line.strip_prefix(name))?;
        line.parse::<u64>().ok()
    };
    output.status.success().then_some(Loose {
        objects: number("count: ")?,
        bytes: number("size: ")? << 10,
        packed: number("size-pack: ")? << 10,
    })
}

/// Pack the loose objects of `root`, then remove their files. Returns the bytes saved.
///
/// Killed at any point, this leaves every object in a file, a pack or both.
pub(crate) fn pack(root: &Path, before: Loose) -> Result<u64> {
    let ids = ids(&root.join(".git/objects"))?;
    let base = ".git/objects/pack/pack";
    let names = run(root, &["pack-objects", "-q", base], &ids)?;
    let packs: Vec<_> = names.lines().map(|name| format!("{base}-{name}")).collect();
    // Git does not compare what it reads from an object file with the file's name.
    let indexes: Vec<_> = packs.iter().map(|pack| format!("{pack}.idx")).collect();
    let mut verify = vec!["verify-pack"];
    verify.extend(indexes.iter().map(String::as_str));
    if let Err(error) = run(root, &verify, "") {
        for pack in packs {
            for extension in ["idx", "rev", "pack"] {
                let _ = fs::remove_file(root.join(format!("{pack}.{extension}")));
            }
        }
        return Err(error);
    }
    run(root, &["prune-packed", "-q"], "")?;
    let after = count(root).ok_or("cannot count the objects")?;
    Ok((before.bytes + before.packed).saturating_sub(after.bytes + after.packed))
}

/// The names of all loose objects below `objects`, one per line.
fn ids(objects: &Path) -> io::Result<String> {
    let hex = |name: &str| name.bytes().all(|byte| byte.is_ascii_hexdigit());
    let mut ids = String::new();
    for dir in fs::read_dir(objects)? {
        let name = dir?.file_name();
        let Some(start) = name.to_str().filter(|name| name.len() == 2 && hex(name)) else {
            continue;
        };
        for object in fs::read_dir(objects.join(start))? {
            let name = object?.file_name();
            // SHA-1 or SHA-256; anything else is a temporary file.
            let object = |name: &&str| matches!(name.len(), 38 | 62) && hex(name);
            if let Some(rest) = name.to_str().filter(object) {
                ids.extend([start, rest, "\n"]);
            }
        }
    }
    Ok(ids)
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
        return Err(format!("git {} failed: {}", args[0], error.trim()).into());
    }
    written?;
    Ok(String::from_utf8(output.stdout)?)
}
