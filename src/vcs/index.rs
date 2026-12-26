//! Lookup of the paths listed in a Git index.
use super::{git, git_read};
use crate::{Result, fs::read_regular};
use std::{
    ffi::{OsStr, OsString},
    ops::Range,
    path::Path,
};

/// The largest index that is read. For others, Git lists the paths.
const INDEX_LIMIT: u64 = 128 * 1024 * 1024;

/// Tracked paths, ASCII-lowercased and sorted, packed into one buffer.
#[derive(Default)]
pub(super) struct TrackedPaths {
    names: Vec<u8>,
    paths: Vec<Range<usize>>,
}

impl TrackedPaths {
    /// Read the index file at `path`, unless it is in a format that is not known here.
    pub(super) fn read(path: &Path) -> Option<Self> {
        Some(Self::parse(&read_regular(path, INDEX_LIMIT)?)?.sorted())
    }

    /// Let Git list the index of the worktree at `root`, in whatever format it is.
    pub(super) fn list(root: &Path) -> Result<Self> {
        let output = git(root, &["ls-files", "-z"], None)?;
        if !output.status.success() {
            return Err(format!("git ls-files failed at {root:?}").into());
        }
        let (names, mut start) = (output.stdout, 0);
        let mut paths = Vec::new();
        for (end, _) in names.iter().enumerate().filter(|(_, byte)| **byte == 0) {
            paths.push(start..end);
            start = end + 1;
        }
        Ok(Self { names, paths }.sorted())
    }

    fn sorted(mut self) -> Self {
        let Self { names, paths } = &mut self;
        names.make_ascii_lowercase();
        paths.sort_unstable_by(|a, b| names[a.clone()].cmp(&names[b.clone()]));
        self
    }

    /// Decode versions 2 to 4 of `gitformat-index`, with SHA-1 names. Everything up to
    /// the checksum must add up, and no extension may change what the entries mean.
    fn parse(index: &[u8]) -> Option<Self> {
        let number = |at: usize| Some(u32::from_be_bytes(*index.get(at..)?.first_chunk()?));
        let version = number(4)?;
        if !index.starts_with(b"DIRC") || !(2..=4).contains(&version) {
            return None;
        }
        let end = index.len().checked_sub(20)?;
        let (mut names, mut paths) = (Vec::new(), Vec::<Range<usize>>::new());
        let mut at = 12;
        for _ in 0..number(8)? {
            let flags = u16::from_be_bytes(*index.get(at + 60..)?.first_chunk()?);
            let extended = flags & 0x4000 != 0;
            let mut name = at + if extended { 64 } else { 62 };
            let start = names.len();
            if version == 4 {
                // Shares all but the last `cut` bytes of the name before it.
                let mut cut = 0;
                loop {
                    let byte = *index.get(name)?;
                    name += 1;
                    cut += usize::from(byte & 0x7f);
                    if byte < 0x80 {
                        break;
                    }
                    cut = (cut + 1).checked_mul(0x80)?;
                }
                let before = paths.last().cloned().unwrap_or(0..0);
                let kept = before.len().checked_sub(cut)?;
                names.extend_from_within(before.start..before.start + kept);
            }
            let rest = index.get(name..end)?;
            let length = rest.iter().position(|&byte| byte == 0)?;
            names.extend_from_slice(&rest[..length]);
            let path = start..names.len();
            if path.is_empty() || path.len().min(0xfff) != usize::from(flags & 0xfff) {
                return None;
            }
            paths.push(path);
            name += length;
            // Before version 4, zeros fill an entry up to a multiple of 8 bytes.
            at = if version == 4 {
                name + 1
            } else {
                at + ((name - at + 8) & !7)
            };
        }
        while at < end {
            // Git cannot read an index without knowing an extension in lowercase.
            if !index[at].is_ascii_uppercase() {
                return None;
            }
            at = at.checked_add(8)?.checked_add(number(at + 4)? as usize)?;
        }
        (at == end).then_some(Self { names, paths })
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.paths.len()
    }

    /// Whether a tracked path could be `key` or lie beneath it, however Git spells the
    /// components that are not ASCII.
    pub(super) fn may_contain(&self, key: &[u8]) -> bool {
        let folded = key.to_ascii_lowercase();
        self.paths.iter().any(|path| {
            let mut names = self.names[path.clone()].split(|&byte| byte == b'/');
            folded.split(|&byte| byte == b'/').all(|wanted| {
                let name = names.next();
                name.is_some_and(|name| !wanted.is_ascii() || name == wanted)
            })
        })
    }

    /// Test whether `key` exactly matches a tracked path or is its directory prefix.
    pub(super) fn contains(&self, key: &[u8]) -> bool {
        let mut folded = key.to_ascii_lowercase();
        if self
            .paths
            .binary_search_by(|path| self.names[path.clone()].cmp(&folded))
            .is_ok()
        {
            return true;
        }
        // Search for the slash separately: a sibling like `out-old` can sort before `out/file`.
        folded.push(b'/');
        let first = self
            .paths
            .partition_point(|path| self.names[path.clone()] < *folded);
        self.paths
            .get(first)
            .is_some_and(|path| self.names[path.clone()].starts_with(&folded))
    }
}

/// Ask Git whether `relative` names a tracked path, using a literal case-insensitive pathspec.
pub(super) fn git_tracked(root: &Path, relative: &OsStr) -> Result<bool> {
    let mut pathspec = OsString::from(":(top,literal,icase)");
    pathspec.push(relative);
    // Any listed path means tracked; Git is stopped at its first byte.
    match git_read(root, &["ls-files", "-z", "--"], Some(&pathspec), 0)? {
        (_, None) => Ok(true),
        (status, Some(_)) if status.success() => Ok(false),
        _ => Err(format!("git ls-files failed at {root:?}").into()),
    }
}
