//! Read-only discovery: a depth-first walk in name order that emits findings
//! as it goes. Beneath a protected directory only review findings remain.
//!
//! The walk never enters an application bundle, reports a directory it cannot
//! read instead of failing, and closes each directory before descending, so its
//! open handles do not grow with depth.

use super::{
    display_path,
    plan::{Candidate, CompressionCandidate, DirectoryCandidate, FileCandidate},
    removal::{self, Decision},
    scope::Scope,
};
use crate::{
    Result,
    compression::{self, eligible::Stamp},
    fs::{EntryKind, EntryMetadata, Identity, RelativePath, present, unreadable},
    protection::{self, KEEP_MARKER, Protection},
    rules::file as file_rules,
    rules::review::{self, ReviewFiles},
    rules::{ToolFilter, WORKTREE},
    vcs::{
        VerifiedWorktrees,
        worktrees::{self, Inspection},
    },
};
use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    fs::{self, FileType},
    io,
    path::{Path, PathBuf},
};

/// Attach `path` to an I/O error so a failed scan names what it could not read.
fn at(path: &Path) -> impl FnOnce(io::Error) -> Box<dyn std::error::Error> + '_ {
    move |error| format!("{path:?}: {error}").into()
}

/// The names and types in `dir`, as owned data. On Unix a `DirEntry` keeps its
/// directory open, so holding entries while recursing would use one file
/// descriptor per level.
fn read_entries(dir: &Path) -> io::Result<Vec<(OsString, FileType)>> {
    fs::read_dir(dir)?
        .map(|entry| {
            let entry = entry?;
            Ok((entry.file_name(), entry.file_type()?))
        })
        .collect()
}

/// What discovery makes of a file named like a generated build file.
enum FileDecision {
    Eligible(FileCandidate),
    Protected(Protection),
    /// Recognized, but its tool is not selected with `--only`.
    Unselected,
    /// Unrecognized, or kept by version control; treated as an ordinary file.
    Other,
}

/// One discovery result. Protected and review paths are relative to the root.
pub(super) enum Finding<'a> {
    Candidate(Candidate),
    Compression(CompressionCandidate),
    Protected { path: &'a Path, reason: Protection },
    Review { path: &'a Path, bytes: u64 },
}

/// Settings for review-only and compression findings; absent when cleaning a selection.
#[derive(Clone, Copy)]
pub(super) struct ReviewOptions {
    /// Files at least this large are reviewed and, if enabled, compressed.
    pub(super) threshold: u64,
    pub(super) compress_level: Option<u8>,
}

/// Walk `scope.root` and emit each finding. With `allow_cleanup` false (the
/// root is kept or inside a foreign checkout) only review findings remain.
pub(super) fn discover(
    scope: &Scope,
    tools: &ToolFilter,
    root_metadata: &EntryMetadata,
    allow_cleanup: bool,
    review: Option<ReviewOptions>,
    mut emit: impl FnMut(Finding<'_>) -> Result<()>,
) -> Result<()> {
    let mut walker = Walker {
        scope,
        tools,
        review,
        verified: VerifiedWorktrees::default(),
        seen_checkouts: HashSet::new(),
        separate_checkouts: Vec::new(),
        emit: &mut emit,
    };
    if let Some(linked) = &scope.linked_root
        && !protection::kept_by_ancestor(&scope.root)?
    {
        walker.visit_project(&linked.owner)?;
    }
    walker.walk(&scope.root, root_metadata, allow_cleanup)?;
    // A checkout reported as a worktree already explains itself.
    for path in std::mem::take(&mut walker.separate_checkouts) {
        if !walker.seen_checkouts.contains(&path) {
            walker.protected(&path, Protection::SeparateCheckout)?;
        }
    }
    Ok(())
}

struct Walker<'a> {
    scope: &'a Scope,
    tools: &'a ToolFilter,
    review: Option<ReviewOptions>,
    /// Git snapshots reused across the walk.
    verified: VerifiedWorktrees,
    /// Worktrees already reported, so each appears once.
    seen_checkouts: HashSet<PathBuf>,
    /// Nested linked or submodule checkouts the walk stopped at.
    separate_checkouts: Vec<PathBuf>,
    emit: &'a mut dyn FnMut(Finding<'_>) -> Result<()>,
}

impl Walker<'_> {
    /// Visit the entries of `dir`. A nested linked checkout or Git
    /// administrative directory is skipped whole; an unreadable one is protected.
    fn walk(
        &mut self,
        dir: &Path,
        metadata: &EntryMetadata,
        mut allow_cleanup: bool,
    ) -> Result<()> {
        let entries = protection::administrative_dir(dir)
            .and_then(|admin| (!admin).then(|| read_entries(dir)).transpose());
        let mut entries = match entries {
            Ok(Some(entries)) => entries,
            Ok(None) => return Ok(()),
            Err(error) if unreadable(&error) => {
                return self.protected(dir, Protection::Unreadable);
            }
            Err(error) => return Err(at(dir)(error)),
        };
        let is_main_project = match entries.iter().find(|(name, _)| name == ".git") {
            Some((_, ty)) if ty.is_dir() => true,
            Some(_) if dir != self.scope.root => {
                if allow_cleanup {
                    self.separate_checkouts.push(dir.to_owned());
                }
                return Ok(());
            }
            Some(_) if self.scope.linked_root.is_none() => return Ok(()),
            _ => false,
        };
        if allow_cleanup && entries.iter().any(|(name, _)| name == KEEP_MARKER) {
            self.protected(dir, Protection::KeepMarker)?;
            allow_cleanup = false;
        }
        if !allow_cleanup && self.review.is_none() {
            return Ok(());
        }
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        if is_main_project && allow_cleanup && !self.visit_project(dir)? {
            return Ok(());
        }
        let review = self.review.map(|options| {
            let files =
                review::for_directory(dir, entries.iter().map(|(name, _)| name.as_os_str()));
            (options, files)
        });
        for (name, ty) in entries {
            if protection::metadata_name(&name) {
                continue;
            }
            if ty.is_dir() {
                self.visit_directory(&dir.join(&name), metadata, allow_cleanup)?;
            } else if ty.is_file() {
                self.visit_file(dir, &name, metadata, allow_cleanup, review.as_ref())?;
            }
        }
        Ok(())
    }

    fn visit_directory(
        &mut self,
        path: &Path,
        parent_metadata: &EntryMetadata,
        mut allow_cleanup: bool,
    ) -> Result<()> {
        let metadata = match EntryMetadata::read_child(path, parent_metadata, EntryKind::is_dir) {
            Ok(Some(metadata)) => metadata,
            Ok(None) => return Ok(()),
            Err(error) if unreadable(&error) => {
                return self.protected(path, Protection::Unreadable);
            }
            Err(error) => return Err(at(path)(error)),
        };
        // A bundle is sealed by its signature and never entered. Recognized
        // outputs that contain built bundles were matched before descending.
        if protection::application_bundle(path) {
            return self.protected(path, Protection::ApplicationBundle);
        }
        if allow_cleanup {
            let decision = removal::inspect(
                &self.scope.root,
                path,
                &mut self.verified,
                self.tools,
                self.scope.cutoff,
            )?;
            match decision {
                Decision::Eligible(removal) => {
                    let item = DirectoryCandidate {
                        path: self.relative(path)?,
                        identity: Identity::from_metadata(
                            &path.symlink_metadata().map_err(at(path))?,
                        ),
                        removal,
                    };
                    return (self.emit)(Finding::Candidate(Candidate::Directory(item)));
                }
                // An active or unselected output is still an output: its
                // contents are neither candidates nor worth reviewing.
                // An unreadable output cannot be reviewed either.
                Decision::Protected(
                    reason @ (Protection::RecentlyModified | Protection::Unreadable),
                ) => {
                    return self.protected(path, reason);
                }
                Decision::Unselected => return Ok(()),
                Decision::Protected(reason) => {
                    self.protected(path, reason)?;
                    allow_cleanup = false;
                }
                Decision::Unrecognized => (),
            }
        }
        self.walk(path, &metadata, allow_cleanup)
    }

    fn visit_file(
        &mut self,
        dir: &Path,
        name: &OsStr,
        parent_metadata: &EntryMetadata,
        allow_cleanup: bool,
        review: Option<&(ReviewOptions, ReviewFiles)>,
    ) -> Result<()> {
        let path = dir.join(name);
        let mut compressible = allow_cleanup;
        if allow_cleanup && file_rules::possible_name(Path::new(name)) {
            match self.generated_file(dir, &path, parent_metadata)? {
                FileDecision::Eligible(item) => {
                    return (self.emit)(Finding::Candidate(Candidate::File(item)));
                }
                FileDecision::Protected(reason) => return self.protected(&path, reason),
                // A generated file of another tool is not the user's data to archive.
                FileDecision::Unselected => compressible = false,
                FileDecision::Other => (),
            }
        }
        let Some((options, review)) = review else {
            return Ok(());
        };
        let bytes = path.symlink_metadata().map_err(at(&path))?.len();
        let large = bytes >= options.threshold;
        if !large && !review.matches(dir, name) {
            return Ok(());
        }
        if compressible
            && large
            && bytes != 0
            && let Some(level) = options.compress_level
            && let Some(item) = self.compression_candidate(&path, parent_metadata, level)?
        {
            return (self.emit)(Finding::Compression(item));
        }
        (self.emit)(Finding::Review {
            path: path.strip_prefix(&self.scope.root)?,
            bytes,
        })
    }

    /// Classify a file whose name suggests a generated build file.
    fn generated_file(
        &mut self,
        dir: &Path,
        path: &Path,
        parent_metadata: &EntryMetadata,
    ) -> Result<FileDecision> {
        if EntryMetadata::read_child(path, parent_metadata, |_| true)
            .map_err(at(path))?
            .is_none()
        {
            return Ok(FileDecision::Other);
        }
        let Some(hint) = file_rules::recognize(path, &self.scope.root) else {
            return Ok(FileDecision::Other);
        };
        if !self.tools.selects(hint.tool()) {
            return Ok(FileDecision::Unselected);
        }
        if removal::protection_during_scan(&mut self.verified, dir, path).is_some() {
            return Ok(FileDecision::Other);
        }
        let metadata = path.symlink_metadata().map_err(at(path))?;
        if let Some(reason) = protection::staleness(metadata.modified()?, self.scope.cutoff) {
            return Ok(FileDecision::Protected(reason));
        }
        Ok(FileDecision::Eligible(FileCandidate {
            path: self.relative(path)?,
            bytes: metadata.len(),
            identity: Identity::from_metadata(&metadata),
            hint,
        }))
    }

    /// Require both the source and destination names to be eligible in every enclosing repository.
    fn compression_candidate(
        &mut self,
        path: &Path,
        parent_metadata: &EntryMetadata,
        level: u8,
    ) -> Result<Option<CompressionCandidate>> {
        let destination = compression::destination(path);
        if compression::reserved(path) || present(&destination).map_err(at(&destination))? {
            return Ok(None);
        }
        if EntryMetadata::read_child(path, parent_metadata, |_| true)
            .map_err(at(path))?
            .is_none()
        {
            return Ok(None);
        }
        let Some(stamp) = Stamp::read(path).map_err(at(path))? else {
            return Ok(None);
        };
        let parent = path.parent().ok_or("missing compression parent")?;
        if removal::protection_during_scan(&mut self.verified, parent, path).is_some()
            || removal::protection_during_scan(&mut self.verified, parent, &destination).is_some()
        {
            return Ok(None);
        }
        Ok(Some(CompressionCandidate {
            path: self.relative(path)?,
            stamp,
            level,
        }))
    }

    /// Return whether independent cleanup may proceed in this directory.
    fn visit_project(&mut self, dir: &Path) -> Result<bool> {
        let Some(checkouts) = worktrees::checkouts(dir)? else {
            self.protected(dir, Protection::VersionControlMetadata)?;
            return Ok(false);
        };
        // Worktree candidates need `worktree` selected; the project check above still applies.
        if !self.tools.selects(WORKTREE) {
            return Ok(true);
        }
        for registration in checkouts {
            let path = &registration.path;
            if self.seen_checkouts.contains(path) || !self.scope.checkout_route(path) {
                continue;
            }
            match worktrees::inspect_registered(
                &self.scope.root,
                dir,
                &registration,
                self.scope.cutoff,
            )? {
                Inspection::Eligible(item) => {
                    (self.emit)(Finding::Candidate(Candidate::Worktree(item)))?;
                }
                Inspection::Protected(reason) => self.protected(path, reason)?,
                Inspection::Retained => continue,
            }
            self.seen_checkouts.insert(registration.path);
        }
        Ok(true)
    }

    fn protected(&mut self, path: &Path, reason: Protection) -> Result<()> {
        let path = if path == self.scope.root {
            Path::new(".")
        } else {
            display_path(&self.scope.root, path)
        };
        (self.emit)(Finding::Protected { path, reason })
    }

    fn relative(&self, path: &Path) -> Result<RelativePath> {
        Ok(RelativePath::try_from(
            path.strip_prefix(&self.scope.root)?.to_owned(),
        )?)
    }
}
