//! Git checkout scope shared by discovery and pre-deletion revalidation.

use crate::{
    Result,
    relative_path::RelativePath,
    removal, tree,
    worktrees::{self, LinkedRoot},
};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(super) fn inside_opaque_checkout(path: Option<&Path>) -> Result<bool> {
    for ancestor in path.into_iter().flat_map(Path::ancestors) {
        if worktrees::opaque_checkout(ancestor)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) struct ScanScope {
    pub(super) root: PathBuf,
    pub(super) linked_root: Option<LinkedRoot>,
    pub(super) worktree_cutoff: SystemTime,
}

impl ScanScope {
    pub(super) fn blocks_descendants(&self, path: &Path) -> Result<bool> {
        Ok(worktrees::opaque_checkout(path)? || removal::blocks_descendants(&self.root, path)?)
    }

    /// In-root checkouts must obey the same traversal boundaries as other candidates.
    pub(super) fn checkout_route(&self, path: &Path) -> bool {
        let Ok(relative) = path.strip_prefix(&self.root) else {
            return true;
        };
        let Ok(route) = RelativePath::try_from(relative.to_owned()) else {
            return false;
        };
        tree::validate_route(&self.root, &route, |ancestor| {
            self.blocks_descendants(ancestor)
        })
        .is_ok()
    }

    /// A scan can enter an opaque checkout only if it was the explicitly verified root.
    pub(super) fn revalidate(&self) -> Result<()> {
        let changed = match &self.linked_root {
            Some(expected) => worktrees::linked_root(&self.root)?.as_ref() != Some(expected),
            None => worktrees::opaque_checkout(&self.root)?,
        };
        if changed || inside_opaque_checkout(self.root.parent())? {
            return Err(format!("Git checkout scope changed: {:?}", self.root).into());
        }
        Ok(())
    }
}
