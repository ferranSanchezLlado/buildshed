//! Cleanup candidates and exact selection of preview paths.

use super::{display_path, projects::ScanScope};
use crate::{
    Result,
    compression::eligible::Stamp,
    fs::{Identity, RelativePath},
    removal::Removal,
    rules,
    worktrees::Measured,
};
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
};

/// A scan's root and the eligible cleanup candidates discovered beneath it.
pub(crate) struct Plan {
    pub(super) scope: ScanScope,
    pub(super) candidates: Vec<Candidate>,
    pub(super) compressions: Vec<CompressionCandidate>,
    pub(super) compression_enabled: bool,
}

/// Identifying detail associated with a removal candidate.
pub(super) enum Description<'a> {
    Artifact(&'a str),
    Worktree(&'a str),
}

pub(super) enum Candidate {
    Worktree(Measured),
    Directory(DirectoryCandidate),
    File(FileCandidate),
}

pub(super) struct DirectoryCandidate {
    pub(super) path: RelativePath,
    pub(super) removal: Removal,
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

    pub(super) fn description(&self) -> Description<'_> {
        match self {
            Self::Worktree(item) => Description::Worktree(item.branch()),
            Self::Directory(item) => Description::Artifact(item.removal.hint()),
            Self::File(item) => Description::Artifact(item.hint.label()),
        }
    }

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

    pub(super) fn order_candidates(&mut self) {
        // Keep discovery order within each kind. Selected previews and deletion
        // process worktrees first, followed by directories, then files.
        self.candidates.sort_by_key(Candidate::apply_order);
    }

    /// Keep only exact preview paths. All requests must match before the plan can be applied.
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
            return Err(format!("not a verified removal candidate: {path:?}").into());
        }
        Ok(self)
    }
}
