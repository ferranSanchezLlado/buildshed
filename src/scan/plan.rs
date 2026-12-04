//! The candidates a scan found, and exact selection of preview paths.

use super::{display_path, removal::Removal, scope::Scope};
use crate::{
    Result,
    compression::eligible::Stamp,
    fs::{Identity, RelativePath},
    rules,
    vcs::worktrees::Measured,
};
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
};

/// A scan's scope and the eligible candidates discovered beneath it.
pub(crate) struct Plan {
    pub(super) scope: Scope,
    pub(super) candidates: Vec<Candidate>,
    pub(super) compressions: Vec<CompressionCandidate>,
    /// `--compress` was given, so summaries report compression counts.
    pub(super) compression_enabled: bool,
}

/// Something `clean` deletes.
pub(super) enum Candidate {
    Worktree(Measured),
    Directory(DirectoryCandidate),
    File(FileCandidate),
}

pub(super) struct DirectoryCandidate {
    pub(super) path: RelativePath,
    pub(super) removal: Removal,
    /// Detects a directory replaced after discovery.
    pub(super) identity: Identity,
}

pub(super) struct FileCandidate {
    pub(super) path: RelativePath,
    pub(super) bytes: u64,
    pub(super) identity: Identity,
    pub(super) hint: rules::file::Hint,
}

pub(super) struct CompressionCandidate {
    pub(super) path: RelativePath,
    pub(super) stamp: Stamp,
    pub(super) level: u8,
}

impl Candidate {
    /// The path shown in previews: relative to `root`, or absolute for an
    /// external worktree.
    pub(super) fn path<'a>(&'a self, root: &Path) -> &'a Path {
        match self {
            Self::Worktree(item) => display_path(root, item.path()),
            Self::Directory(item) => item.path.as_path(),
            Self::File(item) => item.path.as_path(),
        }
    }

    pub(super) fn bytes(&self) -> u64 {
        match self {
            Self::Worktree(item) => item.bytes,
            Self::Directory(item) => item.removal.bytes,
            Self::File(item) => item.bytes,
        }
    }

    /// Selection and cleanup handle worktrees, then directories, then files.
    fn apply_order(&self) -> u8 {
        match self {
            Self::Worktree(_) => 0,
            Self::Directory(_) => 1,
            Self::File(_) => 2,
        }
    }
}

impl Plan {
    /// Whether the plan neither deletes nor compresses anything.
    pub(crate) fn is_empty(&self) -> bool {
        self.candidates.is_empty() && self.compressions.is_empty()
    }

    /// Total logical bytes of the removal candidates.
    pub(super) fn bytes(&self) -> u128 {
        self.candidates
            .iter()
            .map(|item| u128::from(item.bytes()))
            .sum()
    }

    /// Sort into apply order, keeping discovery order within each kind.
    pub(super) fn order_candidates(&mut self) {
        self.candidates.sort_by_key(Candidate::apply_order);
    }

    /// Keep only exact preview paths. Every requested path must match, or nothing is kept.
    pub(super) fn select(mut self, paths: &[PathBuf]) -> Result<Self> {
        if let Some(path) = paths.iter().find(|path| {
            path.as_os_str().is_empty()
                || path.components().any(|part| part == Component::ParentDir)
        }) {
            return Err(format!("invalid candidate path: {path:?}").into());
        }
        // Path equality normalizes some spellings; match native units instead.
        let mut unmatched: HashSet<_> = paths.iter().map(|path| path.as_os_str()).collect();
        self.order_candidates();
        self.candidates
            .retain(|item| unmatched.remove(item.path(&self.scope.root).as_os_str()));
        if let Some(path) = paths
            .iter()
            .find(|path| unmatched.contains(path.as_os_str()))
        {
            return Err(format!(
                "not a candidate in this preview: {path:?}; use a path exactly as \
                 `purgo DIR` prints it (relative to DIR); `-v` lists protected paths"
            )
            .into());
        }
        Ok(self)
    }
}
