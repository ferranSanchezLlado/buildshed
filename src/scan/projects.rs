//! Discover Git-managed cleanup only from main projects reached by the walker.

use super::{Plan, Walker};
use crate::{
    Result,
    protection::Protection,
    relative_path::RelativePath,
    removal, tree,
    worktrees::{self, Inspection, Measured},
};
use std::{io::Write, path::Path};

pub(super) fn inside_opaque_checkout(path: Option<&Path>) -> Result<bool> {
    for ancestor in path.into_iter().flat_map(Path::ancestors) {
        if worktrees::opaque_checkout(ancestor)? {
            return Ok(true);
        }
    }
    Ok(false)
}

impl<W: Write> Walker<W> {
    /// Return whether independent cleanup may proceed in this directory.
    pub(super) fn visit_project(&mut self, dir: &Path) -> Result<bool> {
        let Some(checkouts) = worktrees::checkouts(dir)? else {
            self.report_protected(dir, Protection::VersionControlMetadata)?;
            return Ok(false);
        };
        for registration in checkouts {
            let path = &registration.path;
            if self.seen_checkouts.contains(path) || !self.plan.checkout_route(path) {
                continue;
            }
            match worktrees::inspect_registered(
                &self.plan.root,
                dir,
                &registration,
                self.plan.worktree_cutoff,
            )? {
                Inspection::Eligible(item) => {
                    self.reporter.candidate(
                        self.plan.display_path(path),
                        item.bytes,
                        removal::Description::Worktree(item.branch()),
                    )?;
                    self.seen_checkouts.insert(registration.path);
                    self.plan.worktrees.push(item);
                }
                Inspection::Protected(reason) => {
                    self.report_protected(path, reason)?;
                    self.seen_checkouts.insert(registration.path);
                }
                Inspection::Retained => (),
            }
        }
        Ok(true)
    }
}

impl Plan {
    pub(super) fn display_path<'a>(&self, path: &'a Path) -> &'a Path {
        path.strip_prefix(&self.root).unwrap_or(path)
    }

    pub(super) fn blocks_descendants(&self, path: &Path) -> Result<bool> {
        Ok(worktrees::opaque_checkout(path)? || removal::blocks_descendants(&self.root, path)?)
    }

    /// In-root checkouts must obey the same traversal boundaries as other candidates.
    fn checkout_route(&self, path: &Path) -> bool {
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

    pub(super) fn remove_worktree(&self, item: &Measured) -> Result<()> {
        self.check_checkout_scope()?;
        if tree::kept_by_ancestor(&self.root)? {
            return Err(format!(
                "refusing to remove {:?}: {}",
                item.path(),
                Protection::KeepMarker
            )
            .into());
        }
        // The owning project must still be reachable without encountering a
        // different checkout, recognized output, or filesystem boundary.
        let explicit_owner = self
            .linked_root
            .as_ref()
            .map(|linked| linked.owner.as_path());
        if (Some(item.owner()) != explicit_owner
            && item.owner() != self.root
            && (!item.owner().starts_with(&self.root) || !self.checkout_route(item.owner())))
            || !self.checkout_route(item.path())
        {
            return Err(format!("Git worktree scope changed: {:?}", item.path()).into());
        }
        item.remove(&self.root, self.worktree_cutoff)
    }

    pub(super) fn check_checkout_scope(&self) -> Result<()> {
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
