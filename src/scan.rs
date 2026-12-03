//! Read-only discovery and candidate planning. Only [`Plan::delete`] applies a plan.

mod build_files;
mod clean;
mod files;
mod projects;
mod report;

use self::report::Reporter;
use crate::{
    Result,
    boundary::{EntryKind, EntryMetadata},
    compression::{self, eligible::Stamp},
    protection::Protection,
    relative_path::RelativePath,
    removal::{self, Decision, Removal},
    rules,
    tree::{self, Identity},
    vcs::VerifiedWorktrees,
    worktrees::{self, LinkedRoot, Measured},
};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// A scan's root and the eligible cleanup candidates discovered beneath it.
pub(crate) struct Plan {
    root: PathBuf,
    worktree_cutoff: SystemTime,
    linked_root: Option<LinkedRoot>,
    items: Vec<Candidate>,
    worktrees: Vec<Measured>,
    compressions: Vec<CompressionCandidate>,
    files: Vec<FileCandidate>,
    compress_level: Option<u8>,
}

struct CompressionCandidate {
    path: RelativePath,
    stamp: Stamp,
    level: u8,
}
struct FileCandidate {
    path: RelativePath,
    bytes: u64,
    identity: Identity,
    hint: build_files::Hint,
}

/// A candidate's relative location, removal rule, and observed directory identity.
struct Candidate {
    path: RelativePath,
    removal: Removal,
    identity: Identity,
}

/// State shared by one traversal. Git caches and reporting are dropped before the plan is used.
struct Walker<W: Write> {
    plan: Plan,
    threshold: u64,
    verified: VerifiedWorktrees,
    reporter: Reporter<W>,
    seen_checkouts: HashSet<PathBuf>,
}

impl<W: Write> Walker<W> {
    /// Walk a directory, reporting review files and collecting eligible removals.
    fn walk(
        &mut self,
        dir: &Path,
        parent_metadata: &EntryMetadata,
        allow_cleanup: bool,
    ) -> Result<()> {
        if tree::administrative_dir(dir)? {
            return Ok(());
        }
        let mut entries = fs::read_dir(dir)?
            .map(|entry| entry.map(|e| (e.file_name(), e)))
            .collect::<std::io::Result<Vec<_>>>()?;
        let is_main_project = match entries.iter().find(|(name, _)| name == ".git") {
            Some((_, entry)) if entry.file_type()?.is_dir() => true,
            Some(_) if dir != self.plan.root || self.plan.linked_root.is_none() => return Ok(()),
            _ => false,
        };
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let allow_cleanup =
            if allow_cleanup && entries.iter().any(|(name, _)| name == tree::KEEP_MARKER) {
                self.report_protected(dir, Protection::KeepMarker)?;
                false
            } else {
                allow_cleanup
            };
        if is_main_project && allow_cleanup && !self.visit_project(dir)? {
            return Ok(());
        }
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
                    let decision = removal::inspect(&self.plan.root, &path, &mut self.verified)?;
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
                self.walk(&path, &metadata, allow_child_cleanup)?;
            } else if ty.is_file() {
                let bytes = entry.metadata()?.len();
                let path = dir.join(&name);
                if allow_cleanup
                    && build_files::possible_name(&path)
                    && !EntryMetadata::read(&path)?.crosses_from(parent_metadata)?
                    && let Some(hint) = build_files::recognize(&path, &self.plan.root)
                    && removal::protection_during_scan(&mut self.verified, dir, &path).is_none()
                {
                    let relative =
                        RelativePath::try_from(path.strip_prefix(&self.plan.root)?.to_owned())?;
                    let identity = Identity::from_metadata(&entry.metadata()?);
                    self.reporter.candidate(
                        relative.as_path(),
                        bytes,
                        removal::Description::Artifact(hint.label()),
                    )?;
                    self.plan.files.push(FileCandidate {
                        path: relative,
                        bytes,
                        identity,
                        hint,
                    });
                    continue;
                }
                if bytes >= self.threshold || review.matches(&name) {
                    let path = dir.join(&name);
                    if allow_cleanup
                        && bytes >= self.threshold
                        && bytes != 0
                        && let Some(level) = self.plan.compress_level
                        && self.plan_compression(&path, parent_metadata, level)?
                    {
                        continue;
                    }
                    let relative = path.strip_prefix(&self.plan.root)?;
                    self.reporter.review(relative, bytes)?;
                }
            }
        }
        Ok(())
    }

    /// Record a plain large file only if both its names are eligible in every enclosing repository.
    fn plan_compression(
        &mut self,
        path: &Path,
        parent_metadata: &EntryMetadata,
        level: u8,
    ) -> Result<bool> {
        if compression::reserved(path) || crate::present(&compression::destination(path))? {
            return Ok(false);
        }
        if EntryMetadata::read(path)?.crosses_from(parent_metadata)? {
            return Ok(false);
        }
        let Some(stamp) = Stamp::read(path)? else {
            return Ok(false);
        };
        let parent = path.parent().ok_or("missing compression parent")?;
        if removal::protection_during_scan(&mut self.verified, parent, path).is_some()
            || removal::protection_during_scan(
                &mut self.verified,
                parent,
                &compression::destination(path),
            )
            .is_some()
        {
            return Ok(false);
        }
        let relative = RelativePath::try_from(path.strip_prefix(&self.plan.root)?.to_owned())?;
        self.reporter
            .compress(relative.as_path(), stamp.bytes, level)?;
        self.plan.compressions.push(CompressionCandidate {
            path: relative,
            stamp,
            level,
        });
        Ok(true)
    }

    /// Print why cleanup is disabled for a directory.
    fn report_protected(&mut self, dir: &Path, reason: Protection) -> Result<()> {
        let relative = if dir == self.plan.root {
            Path::new(".")
        } else {
            self.plan.display_path(dir)
        };
        self.reporter.protected(relative, reason)
    }

    /// Report and retain an eligible removal candidate.
    fn record(&mut self, path: &Path, removal: Removal) -> Result<()> {
        let relative = RelativePath::try_from(path.strip_prefix(&self.plan.root)?.to_owned())?;
        let identity = Identity::from_metadata(&path.symlink_metadata()?);
        self.reporter
            .candidate(relative.as_path(), removal.bytes, removal.description())?;
        self.plan.items.push(Candidate {
            path: relative,
            identity,
            removal,
        });
        Ok(())
    }
}

/// Print a preview and collect eligible directories. `large_mib` affects file
/// review and optional compression eligibility; `older_than_days` controls linked-checkout age.
///
/// # Errors
/// Returns an error if the root, traversal, or candidate inspection is invalid.
pub(crate) fn scan(
    root: &Path,
    large_mib: u64,
    older_than_days: u64,
    json: bool,
    compress_level: Option<u8>,
) -> Result<Plan> {
    let compress_level = compress_level.filter(|level| *level != 0);
    if compress_level.is_some()
        && !cfg!(any(
            target_os = "macos",
            target_os = "linux",
            target_os = "windows"
        ))
    {
        return Err("large-file compression is unsupported on this platform".into());
    }
    let stdout = std::io::stdout();
    let root = root.canonicalize()?;
    tree::check_scan_root(&root)?;
    let threshold = large_mib
        .checked_mul(1024 * 1024)
        .ok_or("threshold is too large")?;
    let root_metadata = EntryMetadata::read(&root)?;
    if !matches!(root_metadata.kind, EntryKind::Directory) {
        return Err(format!("scan root is not a directory: {root:?}").into());
    }
    let parent = root.parent();
    let inherited_keep = parent
        .map(tree::kept_by_ancestor)
        .transpose()?
        .unwrap_or(false);
    let allow_cleanup = !inherited_keep && !projects::inside_opaque_checkout(parent)?;
    let linked_root = if allow_cleanup {
        worktrees::linked_root(&root)?
    } else {
        None
    };
    let mut walker = Walker {
        plan: Plan {
            root: root.clone(),
            items: Vec::new(),
            compressions: Vec::new(),
            files: Vec::new(),
            compress_level,
            worktree_cutoff: worktrees::cutoff(older_than_days),
            linked_root,
            worktrees: Vec::new(),
        },
        threshold,
        verified: VerifiedWorktrees::default(),
        reporter: Reporter::new(stdout.lock(), json),
        seen_checkouts: HashSet::new(),
    };
    if inherited_keep {
        walker.report_protected(&root, Protection::KeepMarker)?;
    }
    if let Some(linked) = &walker.plan.linked_root
        && !tree::kept_by_ancestor(&root)?
    {
        let owner = linked.owner.clone();
        walker.visit_project(&owner)?;
    }
    walker.walk(&root, &root_metadata, allow_cleanup)?;
    let plan = walker.plan;
    let bytes = plan
        .items
        .iter()
        .map(|item| u128::from(item.removal.bytes))
        .sum::<u128>()
        + plan
            .files
            .iter()
            .map(|item| u128::from(item.bytes))
            .sum::<u128>()
        + plan
            .worktrees
            .iter()
            .map(|item| u128::from(item.bytes))
            .sum::<u128>();
    walker.reporter.summary(
        plan.items.len() + plan.files.len() + plan.worktrees.len(),
        bytes,
        compress_level.map(|_| plan.compressions.len()),
    )?;
    Ok(plan)
}
