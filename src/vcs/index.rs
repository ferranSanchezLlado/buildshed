//! Memory-bounded lookup of paths listed in a Git index.
use super::git_read;
use crate::Result;
use std::{
    ffi::{OsStr, OsString},
    ops::Range,
    path::Path,
};

/// Memory budget for one worktree's cached index.
pub(super) const INDEX_LIMIT: usize = 4 * 1024 * 1024;
/// Memory budget for all cached indexes together.
pub(super) const TOTAL_INDEX_LIMIT: usize = 16 * 1024 * 1024;

/// Tracked paths, ASCII-lowercased and sorted, packed into one buffer.
pub(super) struct TrackedPaths {
    names: Box<[u8]>,
    paths: Box<[Range<usize>]>,
}

impl TrackedPaths {
    /// Read and sort the tracked paths if their storage fits within `limit`.
    pub(super) fn read(root: &Path, limit: usize) -> Option<Self> {
        if limit == 0 {
            return None;
        }
        let args = ["ls-files", "--cached", "--deduplicate", "-z"];
        let (status, Some(mut names)) = git_read(root, &args, None, limit).ok()? else {
            return None;
        };
        if !status.success() {
            return None;
        }

        let count = names.iter().filter(|&&byte| byte == 0).count();
        if names.len() + count * size_of::<Range<usize>>() > limit {
            return None;
        }
        names.make_ascii_lowercase();
        let mut paths = Vec::with_capacity(count);
        let mut start = 0;
        for name in names.split_inclusive(|&byte| byte == 0) {
            if name.len() <= 1 || name.last() != Some(&0) {
                return None;
            }
            paths.push(start..start + name.len() - 1);
            start += name.len();
        }
        paths.sort_unstable_by(|a, b| names[a.clone()].cmp(&names[b.clone()]));
        Some(Self {
            names: names.into_boxed_slice(),
            paths: paths.into_boxed_slice(),
        })
    }

    /// Return the memory occupied by the cached path bytes and range table.
    pub(super) fn bytes_used(&self) -> usize {
        self.names.len() + size_of_val(self.paths.as_ref())
    }

    /// Test whether `key` exactly matches a tracked path or is its directory prefix.
    pub(super) fn contains(&self, key: &[u8]) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        let mut folded = Vec::with_capacity(key.len() + 1);
        folded.extend_from_slice(key);
        folded.make_ascii_lowercase();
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
