//! Revalidate and apply candidates collected by [`super::scan`].

use super::{
    Plan, build_files,
    plan::{Candidate, CompressionCandidate, DirectoryCandidate, FileCandidate},
};
use crate::{
    Result, compression,
    protection::Protection,
    tree::{self, Identity},
    vcs::VerifiedWorktrees,
    worktrees::{self, Measured},
};

impl Plan {
    /// Consume this scan's candidates, revalidating each immediately before removal.
    ///
    /// # Errors
    /// Stops at the first failed check or deletion. Earlier deletions stand;
    /// a failed directory removal may itself be partial.
    pub(crate) fn delete(mut self) -> Result<()> {
        self.order_candidates();
        let mut bytes = 0_u128;
        for (deleted, item) in self.candidates.iter().enumerate() {
            let path = item.path(&self.scope.root);
            match item {
                Candidate::Worktree(item) => self.remove_worktree(item),
                Candidate::Directory(item) => self.remove_directory(item),
                Candidate::File(item) => self.remove_file(item),
            }
            .map_err(|err| {
                format!("stopped at {path:?}: {err}; {deleted} prior candidates deleted")
            })?;
            let size = item.bytes();
            bytes += u128::from(size);
            match item {
                Candidate::File(item) => {
                    println!("DELETED   {size:>12} B  {path:?}  [{}]", item.hint.label());
                }
                _ => println!("DELETED   {size:>12} B  {path:?}"),
            }
        }
        let mut compressed = 0usize;
        let mut reduced = 0_u128;
        for item in &self.compressions {
            if let Some(archive_bytes) = self.compress(item)? {
                compressed += 1;
                let saved = item.stamp.bytes.saturating_sub(archive_bytes);
                reduced += u128::from(saved);
                println!("COMPRESSED {:>12} B saved  {:?}", saved, item.path);
            } else {
                println!("NOT COMPRESSED             {:?}", item.path);
            }
        }
        let deleted = self.candidates.len();
        let noun = if deleted == 1 { "output" } else { "outputs" };
        println!("Deleted {deleted} {noun} ({bytes} logical bytes).");
        if self.compression_enabled {
            println!("Compressed {compressed} files ({reduced} logical bytes saved).");
        }
        Ok(())
    }

    fn remove_worktree(&self, item: &Measured) -> Result<()> {
        let scope = &self.scope;
        scope.revalidate()?;
        if tree::kept_by_ancestor(&scope.root)? {
            return Err(format!(
                "refusing to remove {:?}: {}",
                item.path(),
                Protection::KeepMarker
            )
            .into());
        }
        // The owning project must still be reachable without encountering a
        // different checkout, recognized output, or filesystem boundary.
        let explicit_owner = scope
            .linked_root
            .as_ref()
            .map(|linked| linked.owner.as_path());
        if (Some(item.owner()) != explicit_owner
            && item.owner() != scope.root
            && (!item.owner().starts_with(&scope.root) || !scope.checkout_route(item.owner())))
            || !scope.checkout_route(item.path())
        {
            return Err(format!("Git worktree scope changed: {:?}", item.path()).into());
        }
        item.remove(&scope.root, scope.worktree_cutoff)
    }

    /// Revalidate the directory's route, protection status, and identity before removal.
    fn remove_directory(&self, item: &DirectoryCandidate) -> Result<()> {
        let scope = &self.scope;
        scope.revalidate()?;
        let path = tree::validate_route(&scope.root, &item.path, |ancestor| {
            scope.blocks_descendants(ancestor)
        })?;
        if worktrees::opaque_checkout(&path)? {
            return Err(format!("candidate is a Git checkout: {path:?}").into());
        }
        if tree::kept_by_ancestor(&path)? {
            return Err(format!("refusing to remove {path:?}: {}", Protection::KeepMarker).into());
        }
        if Identity::from_metadata(&path.symlink_metadata()?) != item.identity {
            return Err(format!("candidate directory changed: {path:?}").into());
        }
        item.removal.apply(&scope.root, &path)
    }

    fn remove_file(&self, item: &FileCandidate) -> Result<()> {
        let scope = &self.scope;
        scope.revalidate()?;
        let path = tree::validate_file_route(&scope.root, &item.path, |ancestor| {
            scope.blocks_descendants(ancestor)
        })?;
        let parent = path.parent().ok_or("missing generated file parent")?;
        if tree::kept_by_ancestor(parent)? {
            return Err(format!("refusing to remove {path:?}: {}", Protection::KeepMarker).into());
        }
        let metadata = path.symlink_metadata()?;
        if !metadata.file_type().is_file()
            || Identity::from_metadata(&metadata) != item.identity
            || metadata.len() != item.bytes
            || build_files::recognize(&path, &scope.root) != Some(item.hint)
        {
            return Err(format!("generated file candidate changed: {path:?}").into());
        }
        if VerifiedWorktrees::default()
            .protection(parent, &path)?
            .is_some()
        {
            return Err(format!("generated file candidate is protected: {path:?}").into());
        }
        std::fs::remove_file(path)?;
        Ok(())
    }

    /// Recheck the file route, metadata stamp, and both Git names at each commit point.
    fn compress(&self, item: &CompressionCandidate) -> Result<Option<u64>> {
        let scope = &self.scope;
        let path = scope.root.join(item.path.as_path());
        let validate = || -> Result<()> {
            scope.revalidate()?;
            tree::validate_file_route(&scope.root, &item.path, |ancestor| {
                scope.blocks_descendants(ancestor)
            })?;
            let parent = path.parent().ok_or("missing compression parent")?;
            if tree::kept_by_ancestor(parent)? {
                return Err(
                    format!("refusing to compress {path:?}: {}", Protection::KeepMarker).into(),
                );
            }
            let mut verified = VerifiedWorktrees::default();
            if verified.protection(parent, &path)?.is_some() {
                return Err(format!("compression candidate is protected: {path:?}").into());
            }
            let dest = compression::destination(&path);
            if verified.protection(parent, &dest)?.is_some() {
                return Err(format!("compression destination is protected: {dest:?}").into());
            }
            if compression::eligible::Stamp::read(&path)?.as_ref() != Some(&item.stamp) {
                return Err(format!("compression candidate changed: {path:?}").into());
            }
            Ok(())
        };
        compression::archive(&path, item.level, &item.stamp, validate)
            .map_err(|error| format!("compressing {path:?}: {error}").into())
    }
}
