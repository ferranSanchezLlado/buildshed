//! Read-only discovery and candidate planning. Only [`Plan::delete`] applies a plan.

mod build_files;
mod clean;
mod files;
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
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// A scan's root and the eligible cleanup candidates discovered beneath it.
pub(crate) struct Plan {
    root: PathBuf,
    worktrees: bool,
    items: Vec<Candidate>,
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
                    let decision = removal::inspect(
                        &self.plan.root,
                        &path,
                        self.plan.worktrees,
                        &mut self.verified,
                    )?;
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
                    && self.verified.protection(dir, &path)?.is_none()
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
        if self.verified.protection(parent, path)?.is_some()
            || self
                .verified
                .protection(parent, &compression::destination(path))?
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
            dir.strip_prefix(&self.plan.root)?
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
/// review and optional compression eligibility; `worktrees` enables whole-checkout candidates.
///
/// # Errors
/// Returns an error if the root, traversal, or candidate inspection is invalid.
pub(crate) fn scan(
    root: &Path,
    large_mib: u64,
    worktrees: bool,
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
    let inherited_keep = root
        .parent()
        .map(tree::kept_by_ancestor)
        .transpose()?
        .unwrap_or(false);
    let mut walker = Walker {
        plan: Plan {
            root: root.clone(),
            items: Vec::new(),
            compressions: Vec::new(),
            files: Vec::new(),
            compress_level,
            worktrees,
        },
        threshold,
        verified: VerifiedWorktrees::default(),
        reporter: Reporter::new(stdout.lock(), json),
    };
    if inherited_keep {
        walker.report_protected(&root, Protection::KeepMarker)?;
    }
    walker.walk(&root, &root_metadata, !inherited_keep)?;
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
            .sum::<u128>();
    walker.reporter.summary(
        plan.items.len() + plan.files.len(),
        bytes,
        compress_level.map(|_| plan.compressions.len()),
    )?;
    Ok(plan)
}
