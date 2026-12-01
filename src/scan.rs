//! Read-only discovery and candidate planning. Only [`Plan::delete`] applies a plan.

use crate::protection::Protection;
mod clean;

use crate::{
    Result,
    boundary::{EntryKind, EntryMetadata},
    relative_path::RelativePath,
    removal::{self, Decision, Removal},
    rules,
    tree::{self, Identity},
    vcs::VerifiedWorktrees,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// A scan's root and the eligible cleanup candidates discovered beneath it.
pub(crate) struct Plan {
    root: PathBuf,
    worktrees: bool,
    items: Vec<Candidate>,
}

/// A candidate's relative location, removal rule, and observed directory identity.
struct Candidate {
    path: RelativePath,
    removal: Removal,
    identity: Identity,
}

impl Plan {
    /// Walk a directory, reporting review files and collecting eligible removals.
    fn walk(
        &mut self,
        dir: &Path,
        parent_metadata: &EntryMetadata,
        threshold: u64,
        allow_cleanup: bool,
        verified: &mut VerifiedWorktrees,
    ) -> Result<()> {
        if tree::administrative_dir(dir)? {
            return Ok(());
        }
        let mut entries = fs::read_dir(dir)?
            .map(|entry| entry.map(|e| (e.file_name(), e)))
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let allow_cleanup =
            if allow_cleanup && entries.iter().any(|(name, _)| name == tree::KEEP_MARKER) {
                self.report_protected(dir, Protection::KeepMarker)?;
                false
            } else {
                allow_cleanup
            };
        let review =
            rules::review::for_directory(dir, entries.iter().map(|(name, _)| name.as_os_str()));
        for (name, entry) in entries {
            if tree::metadata_name(&name) {
                continue;
            }
            let ty = entry.file_type()?;
            if ty.is_dir() {
                let path = dir.join(&name);
                let metadata = EntryMetadata::read(&path)?;
                if !matches!(metadata.kind, EntryKind::Directory)
                    || metadata.crosses_from(parent_metadata)?
                {
                    continue;
                }
                let allow_child_cleanup = if allow_cleanup {
                    let decision = removal::inspect(&self.root, &path, self.worktrees, verified)?;
                    match decision {
                        Decision::Eligible(removal) => {
                            self.record(&path, removal)?;
                            continue;
                        }
                        Decision::Protected(reason) => {
                            self.report_protected(&path, reason)?;
                            false
                        }
                        Decision::Unrecognized => true,
                    }
                } else {
                    false
                };
                self.walk(&path, &metadata, threshold, allow_child_cleanup, verified)?;
            } else if ty.is_file() {
                let bytes = entry.metadata()?.len();
                if bytes >= threshold || review.matches(&name) {
                    let path = dir.join(&name);
                    let relative = path.strip_prefix(&self.root)?;
                    println!("REVIEW    {bytes:>12} B  {relative:?}");
                }
            }
        }
        Ok(())
    }

    /// Print why cleanup is disabled for a directory.
    fn report_protected(&self, dir: &Path, reason: Protection) -> Result<()> {
        let relative = if dir == self.root {
            Path::new(".")
        } else {
            dir.strip_prefix(&self.root)?
        };
        println!("PROTECTED                 {relative:?}  [{reason}]");
        Ok(())
    }

    /// Report and retain an eligible removal candidate.
    fn record(&mut self, path: &Path, removal: Removal) -> Result<()> {
        let relative = path.strip_prefix(&self.root)?;
        let (label, detail) = removal.description();
        println!(
            "{label:<9} {:>12} B  {relative:?}  [{detail}]",
            removal.bytes
        );
        self.items.push(Candidate {
            path: RelativePath::try_from(relative.to_owned())?,
            identity: Identity::from_metadata(&path.symlink_metadata()?),
            removal,
        });
        Ok(())
    }
}

/// Print a preview and collect eligible directories. `large_mib` affects file
/// review only; `worktrees` enables whole-checkout candidates.
///
/// # Errors
/// Returns an error if the root, traversal, or candidate inspection is invalid.
pub(crate) fn scan(root: &Path, large_mib: u64, worktrees: bool) -> Result<Plan> {
    let root = root.canonicalize()?;
    tree::check_scan_root(&root)?;
    let threshold = large_mib
        .checked_mul(1024 * 1024)
        .ok_or("threshold is too large")?;
    let mut plan = Plan {
        root: root.clone(),
        items: vec![],
        worktrees,
    };
    let root_metadata = EntryMetadata::read(&root)?;
    if !matches!(root_metadata.kind, EntryKind::Directory) {
        return Err(format!("scan root is not a directory: {root:?}").into());
    }
    let inherited_keep = root
        .parent()
        .map(tree::kept_by_ancestor)
        .transpose()?
        .unwrap_or(false);
    if inherited_keep {
        plan.report_protected(&root, Protection::KeepMarker)?;
    }
    plan.walk(
        &root,
        &root_metadata,
        threshold,
        !inherited_keep,
        &mut VerifiedWorktrees::default(),
    )?;
    let bytes: u128 = plan
        .items
        .iter()
        .map(|item| u128::from(item.removal.bytes))
        .sum();
    println!("{} candidates, {bytes} logical bytes", plan.items.len());
    Ok(plan)
}
