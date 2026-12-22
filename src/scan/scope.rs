//! The scan root and its Git checkout context, shared by discovery and
//! revalidation, and the route checks that keep candidates inside it.

use crate::{
    Result,
    fs::{self, EntryKind, EntryMetadata, RelativePath},
    protection::{self, Cutoff, Protection},
    rules,
    vcs::{
        self,
        worktrees::{self, CheckoutRoot, LinkedWorktree},
    },
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// Whether `path` or an ancestor is a Git checkout buildshed must not enter.
pub(super) fn inside_opaque_checkout(path: Option<&Path>) -> Result<bool> {
    for ancestor in path.into_iter().flat_map(Path::ancestors) {
        if vcs::opaque_checkout(ancestor)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) struct Scope {
    /// The canonical scan root.
    pub(super) root: PathBuf,
    /// Set when the root is itself a verified `.git`-file checkout: a linked
    /// worktree or a submodule. Its owner or superproject stays out of scope.
    pub(super) checkout: Option<CheckoutRoot>,
    /// The linked worktrees beneath the root that discovery entered; empty until
    /// it ends.
    pub(super) worktrees: HashMap<PathBuf, LinkedWorktree>,
    /// Computed once, so discovery and revalidation agree on what is recent.
    pub(super) cutoff: Cutoff,
}

/// What the last component of a candidate route must be.
#[derive(Clone, Copy)]
pub(super) enum RouteTarget {
    File,
    Directory,
}

impl Scope {
    /// The linked worktree at `path`, if its outputs belong to this scan: it is
    /// not locked, and its owner is in scope.
    pub(super) fn linked_worktree(&self, path: &Path) -> Result<Option<LinkedWorktree>> {
        Ok(match worktrees::linked_worktree(path)? {
            Some(worktree) if self.reaches(&worktree.owner)? => Some(worktree),
            _ => None,
        })
    }

    /// Whether discovery entered `path` as a linked worktree that is still the same.
    /// Discovery also walked the route to its owner. Walking it again here would
    /// never end if the owner had moved into the worktree.
    fn entered(&self, path: &Path) -> Result<bool> {
        Ok(match self.worktrees.get(path) {
            Some(expected) => {
                worktrees::linked_worktree(path)?.as_ref() == Some(expected)
                    && !protection::kept_by_ancestor(&expected.owner)?
            }
            None => false,
        })
    }

    /// Whether the repository `owner` is inside the root, reachable without
    /// encountering a different checkout, recognized output, or filesystem
    /// boundary, and free of keep markers.
    pub(super) fn reaches(&self, owner: &Path) -> Result<bool> {
        Ok(
            (owner == self.root || owner.starts_with(&self.root) && self.checkout_route(owner))
                && !protection::kept_by_ancestor(owner)?,
        )
    }

    /// Candidates never sit beneath a checkout discovery did not enter, an
    /// application bundle, or a recognized output, whether that output is
    /// eligible or protected.
    fn blocks_descendants(&self, path: &Path) -> Result<bool> {
        // An entered worktree must stay one, even if its `.git` is gone.
        let foreign = if self.worktrees.contains_key(path) {
            !self.entered(path)?
        } else {
            vcs::opaque_checkout(path)?
        };
        Ok(protection::application_bundle(path)
            || foreign
            || rules::recognize(path, &self.root)?.is_some())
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
    fn validate_route(&self, relative: &RelativePath, target: RouteTarget) -> Result<PathBuf> {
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
                return Err(format!(
                    "candidate is inside a recognized output, bundle, or checkout: {child:?}"
                )
                .into());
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
        let changed = match &self.checkout {
            Some(expected) => worktrees::checkout_root(&self.root)?.as_ref() != Some(expected),
            None => vcs::opaque_checkout(&self.root)?,
        };
        if changed || inside_opaque_checkout(self.root.parent())? {
            return Err(format!("Git checkout scope changed: {:?}", self.root).into());
        }
        Ok(())
    }
}
