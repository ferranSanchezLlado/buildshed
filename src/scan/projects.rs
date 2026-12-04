//! Git checkout scope shared by discovery and pre-deletion revalidation.

use crate::{
    Result,
    fs::{self, EntryKind, EntryMetadata, RelativePath},
    protection::{self, Protection},
    removal, vcs,
    worktrees::{self, LinkedRoot},
};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(super) fn inside_opaque_checkout(path: Option<&Path>) -> Result<bool> {
    for ancestor in path.into_iter().flat_map(Path::ancestors) {
        if vcs::opaque_checkout(ancestor)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) struct ScanScope {
    pub(super) root: PathBuf,
    pub(super) linked_root: Option<LinkedRoot>,
    /// Now minus `--older-than`, computed once: outputs and worktrees modified
    /// since then stay, during discovery and revalidation alike.
    pub(super) cutoff: SystemTime,
}

#[derive(Clone, Copy)]
pub(super) enum RouteTarget {
    File,
    Directory,
}

impl ScanScope {
    fn blocks_descendants(&self, path: &Path) -> Result<bool> {
        Ok(vcs::opaque_checkout(path)? || removal::blocks_descendants(&self.root, path)?)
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
        if !matches!(parent.kind, EntryKind::Directory) || !fs::is_canonical(root)? {
            return Err(format!("scan root changed or is not canonical: {root:?}").into());
        }
        protection::check_scan_root(root)?;

        let path = root.join(relative.as_path());
        let mut current = root.clone();
        for name in relative.as_path() {
            let child = current.join(name);
            if protection::metadata_name(name) || protection::administrative_dir(&current)? {
                return Err(format!("candidate path is protected or changed: {child:?}").into());
            }
            let at_leaf = child == path;
            let expected = match (at_leaf, target) {
                (true, RouteTarget::File) => EntryKind::is_file,
                _ => EntryKind::is_dir,
            };
            let Some(metadata) = EntryMetadata::read_child(&child, &parent, expected)? else {
                return Err(format!("candidate path is protected or changed: {child:?}").into());
            };
            if !at_leaf && self.blocks_descendants(&child)? {
                return Err(format!("candidate is inside a recognized output: {child:?}").into());
            }
            current = child;
            parent = metadata;
        }
        if !fs::is_canonical(&path)? {
            return Err(format!("candidate directory changed: {path:?}").into());
        }
        Ok(path)
    }

    /// Recheck the checkout scope, the route to `relative`, and keep markers
    /// immediately before changing it. Returns the absolute path.
    pub(super) fn recheck(&self, relative: &RelativePath, target: RouteTarget) -> Result<PathBuf> {
        self.revalidate()?;
        let path = self.validate_route(relative, target)?;
        // A file cannot hold a marker itself; directories can.
        let kept_from = match target {
            RouteTarget::Directory => path.as_path(),
            RouteTarget::File => path.parent().ok_or("missing candidate parent")?,
        };
        if protection::kept_by_ancestor(kept_from)? {
            return Err(format!("refusing to change {path:?}: {}", Protection::KeepMarker).into());
        }
        Ok(path)
    }

    /// A scan can enter an opaque checkout only if it was the explicitly verified root.
    pub(super) fn revalidate(&self) -> Result<()> {
        let changed = match &self.linked_root {
            Some(expected) => worktrees::linked_root(&self.root)?.as_ref() != Some(expected),
            None => vcs::opaque_checkout(&self.root)?,
        };
        if changed || inside_opaque_checkout(self.root.parent())? {
            return Err(format!("Git checkout scope changed: {:?}", self.root).into());
        }
        Ok(())
    }
}
