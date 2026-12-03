//! Git checkout scope shared by discovery and pre-deletion revalidation.

use crate::{
    Result,
    boundary::{EntryKind, EntryMetadata},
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

#[derive(Clone, Copy)]
pub(super) enum RouteTarget {
    File,
    Directory,
}

impl ScanScope {
    fn blocks_descendants(&self, path: &Path) -> Result<bool> {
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
        self.validate_route(&route, RouteTarget::Directory).is_ok()
    }

    /// Walk each edge again: only the leaf may be a file or a recognized output.
    pub(super) fn validate_route(
        &self,
        relative: &RelativePath,
        target: RouteTarget,
    ) -> Result<PathBuf> {
        let root = &self.root;
        let mut parent = EntryMetadata::read(root)?;
        if !matches!(parent.kind, EntryKind::Directory)
            || root.canonicalize()?.as_os_str() != root.as_os_str()
        {
            return Err(format!("scan root changed or is not canonical: {root:?}").into());
        }
        tree::check_scan_root(root)?;

        let path = root.join(relative.as_path());
        let mut current = root.clone();
        for name in relative.as_path() {
            let child = current.join(name);
            if tree::metadata_name(name) || tree::administrative_dir(&current)? {
                return Err(format!("candidate path is protected or changed: {child:?}").into());
            }
            let metadata = EntryMetadata::read(&child)?;
            let at_leaf = child == path;
            let expected_kind = match (at_leaf, target) {
                (true, RouteTarget::File) => matches!(metadata.kind, EntryKind::File(_)),
                _ => matches!(metadata.kind, EntryKind::Directory),
            };
            if !expected_kind || metadata.crosses_from(&parent)? {
                return Err(format!("candidate path is protected or changed: {child:?}").into());
            }
            if !at_leaf && self.blocks_descendants(&child)? {
                return Err(format!("candidate is inside a recognized output: {child:?}").into());
            }
            current = child;
            parent = metadata;
        }
        if path.canonicalize()?.as_os_str() != path.as_os_str() {
            return Err(format!("candidate directory changed: {path:?}").into());
        }
        Ok(path)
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
