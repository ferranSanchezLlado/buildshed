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
    cmp::Reverse,
    collections::{BTreeMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(crate) enum Output<'a> {
    Full { json: bool },
    Largest { json: bool, limit: usize },
    Selected(&'a [PathBuf]),
}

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
struct Walker<'a, W: Write> {
    plan: Plan,
    threshold: u64,
    verified: VerifiedWorktrees,
    reporter: Option<&'a mut Reporter<W>>,
    seen_checkouts: HashSet<PathBuf>,
}

impl<W: Write> Walker<'_, W> {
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
        let review = self.reporter.is_some().then(|| {
            rules::review::for_directory(dir, entries.iter().map(|(name, _)| name.as_os_str()))
        });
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
                    if let Some(reporter) = &mut self.reporter {
                        reporter.candidate(
                            relative.as_path(),
                            bytes,
                            removal::Description::Artifact(hint.label()),
                        )?;
                    }
                    self.plan.files.push(FileCandidate {
                        path: relative,
                        bytes,
                        identity,
                        hint,
                    });
                    continue;
                }
                if let Some(review) = &review
                    && (bytes >= self.threshold || review.matches(dir, &name))
                {
                    if allow_cleanup
                        && bytes >= self.threshold
                        && bytes != 0
                        && let Some(level) = self.plan.compress_level
                        && self.plan_compression(&path, parent_metadata, level)?
                    {
                        continue;
                    }
                    if let Some(reporter) = &mut self.reporter {
                        reporter.review(path.strip_prefix(&self.plan.root)?, bytes)?;
                    }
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
        if let Some(reporter) = &mut self.reporter {
            reporter.compress(relative.as_path(), stamp.bytes, level)?;
        }
        self.plan.compressions.push(CompressionCandidate {
            path: relative,
            stamp,
            level,
        });
        Ok(true)
    }

    /// Print why cleanup is disabled for a directory.
    fn report_protected(&mut self, dir: &Path, reason: Protection) -> Result<()> {
        if let Some(reporter) = &mut self.reporter {
            let relative = if dir == self.plan.root {
                Path::new(".")
            } else {
                display_path(&self.plan.root, dir)
            };
            reporter.protected(relative, reason)?;
        }
        Ok(())
    }

    /// Report and retain an eligible removal candidate.
    fn record(&mut self, path: &Path, removal: Removal) -> Result<()> {
        let relative = RelativePath::try_from(path.strip_prefix(&self.plan.root)?.to_owned())?;
        let identity = Identity::from_metadata(&path.symlink_metadata()?);
        if let Some(reporter) = &mut self.reporter {
            reporter.candidate(relative.as_path(), removal.bytes, removal.description())?;
        }
        self.plan.items.push(Candidate {
            path: relative,
            identity,
            removal,
        });
        Ok(())
    }
}

impl Plan {
    fn candidates(&self) -> impl Iterator<Item = (&Path, u64, removal::Description<'_>)> {
        self.worktrees
            .iter()
            .map(|item| {
                (
                    display_path(&self.root, item.path()),
                    item.bytes,
                    removal::Description::Worktree(item.branch()),
                )
            })
            .chain(self.items.iter().map(|item| {
                (
                    item.path.as_path(),
                    item.removal.bytes,
                    item.removal.description(),
                )
            }))
            .chain(self.files.iter().map(|item| {
                (
                    item.path.as_path(),
                    item.bytes,
                    removal::Description::Artifact(item.hint.label()),
                )
            }))
    }

    fn report(&self, reporter: &mut Reporter<impl Write>, output: Output<'_>) -> Result<()> {
        let count = self.items.len() + self.files.len() + self.worktrees.len();
        let bytes = self
            .candidates()
            .map(|(_, bytes, _)| u128::from(bytes))
            .sum();
        match output {
            Output::Full { .. } => reporter.summary(
                count,
                bytes,
                self.compress_level.map(|_| self.compressions.len()),
                None,
            ),
            Output::Largest { limit, .. } => {
                let mut largest = BTreeMap::new();
                for (path, bytes, detail) in self.candidates() {
                    largest.insert((Reverse(bytes), path.as_os_str()), detail);
                    if largest.len() > limit {
                        largest.pop_last();
                    }
                }
                let shown = largest.len();
                let mut shown_bytes = 0;
                for ((Reverse(bytes), path), detail) in largest {
                    reporter.candidate(Path::new(path), bytes, detail)?;
                    shown_bytes += u128::from(bytes);
                }
                reporter.summary(
                    shown,
                    shown_bytes,
                    None,
                    Some((count - shown, bytes - shown_bytes)),
                )
            }
            Output::Selected(_) => {
                for (path, bytes, detail) in self.candidates() {
                    reporter.candidate(path, bytes, detail)?;
                }
                reporter.summary(count, bytes, None, None)
            }
        }
    }
}

fn display_path<'a>(root: &Path, path: &'a Path) -> &'a Path {
    path.strip_prefix(root).unwrap_or(path)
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
    output: Output<'_>,
    compress_level: Option<u8>,
) -> Result<Plan> {
    let streaming = matches!(output, Output::Full { .. });
    let compress_level = compress_level.filter(|level| streaming && *level != 0);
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
    let json = match output {
        Output::Full { json } | Output::Largest { json, .. } => json,
        Output::Selected(_) => false,
    };
    let mut reporter = Reporter::new(stdout.lock(), json);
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
        reporter: streaming.then_some(&mut reporter),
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
    let plan = match output {
        Output::Selected(paths) => walker.plan.select(paths)?,
        _ => walker.plan,
    };
    plan.report(&mut reporter, output)?;
    Ok(plan)
}
