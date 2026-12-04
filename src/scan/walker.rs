//! Read-only discovery. Findings are delivered in traversal order.

use super::{
    build_files, display_path,
    plan::{Candidate, CompressionCandidate, DirectoryCandidate, FileCandidate},
    projects::ScanScope,
};
use crate::{
    Result,
    boundary::{EntryKind, EntryMetadata},
    compression::{self, eligible::Stamp},
    file_io::present,
    protection::Protection,
    relative_path::RelativePath,
    removal::{self, Decision},
    rules::review::{self, ReviewFiles},
    tree::{self, Identity},
    vcs::VerifiedWorktrees,
    worktrees::{self, Inspection},
};
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs::{self, DirEntry},
    path::{Path, PathBuf},
};

pub(super) enum Finding<'a> {
    Candidate(Candidate),
    Compression(CompressionCandidate),
    Protected { path: &'a Path, reason: Protection },
    Review { path: &'a Path, bytes: u64 },
}

#[derive(Clone, Copy)]
pub(super) struct ReviewOptions {
    pub(super) threshold: u64,
    pub(super) compress_level: Option<u8>,
}

pub(super) fn discover(
    scope: &ScanScope,
    root_metadata: &EntryMetadata,
    inherited_keep: bool,
    allow_cleanup: bool,
    review: Option<ReviewOptions>,
    mut emit: impl FnMut(Finding<'_>) -> Result<()>,
) -> Result<()> {
    let mut walker = Walker {
        scope,
        review,
        verified: VerifiedWorktrees::default(),
        seen_checkouts: HashSet::new(),
        emit: &mut emit,
    };
    if inherited_keep {
        walker.protected(&scope.root, Protection::KeepMarker)?;
    }
    if let Some(linked) = &scope.linked_root
        && !tree::kept_by_ancestor(&scope.root)?
    {
        walker.visit_project(&linked.owner)?;
    }
    walker.walk(&scope.root, root_metadata, allow_cleanup)
}

struct Walker<'a> {
    scope: &'a ScanScope,
    review: Option<ReviewOptions>,
    verified: VerifiedWorktrees,
    seen_checkouts: HashSet<PathBuf>,
    emit: &'a mut dyn FnMut(Finding<'_>) -> Result<()>,
}

impl Walker<'_> {
    fn walk(
        &mut self,
        dir: &Path,
        metadata: &EntryMetadata,
        mut allow_cleanup: bool,
    ) -> Result<()> {
        if tree::administrative_dir(dir)? {
            return Ok(());
        }
        let mut entries = fs::read_dir(dir)?
            .map(|entry| entry.map(|entry| (entry.file_name(), entry)))
            .collect::<std::io::Result<Vec<_>>>()?;
        let is_main_project = match entries.iter().find(|(name, _)| name == ".git") {
            Some((_, entry)) if entry.file_type()?.is_dir() => true,
            Some(_) if dir != self.scope.root || self.scope.linked_root.is_none() => return Ok(()),
            _ => false,
        };
        if allow_cleanup && entries.iter().any(|(name, _)| name == tree::KEEP_MARKER) {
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
        for (name, entry) in entries {
            if tree::metadata_name(&name) {
                continue;
            }
            let ty = entry.file_type()?;
            if ty.is_dir() {
                self.visit_directory(&dir.join(&name), metadata, allow_cleanup)?;
            } else if ty.is_file() {
                self.visit_file(dir, &name, &entry, metadata, allow_cleanup, review.as_ref())?;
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
        let metadata = EntryMetadata::read(path)?;
        if !matches!(metadata.kind, EntryKind::Directory)
            || metadata.crosses_from(parent_metadata)?
        {
            return Ok(());
        }
        if allow_cleanup {
            match removal::inspect(&self.scope.root, path, &mut self.verified)? {
                Decision::Eligible(removal) => {
                    let item = DirectoryCandidate {
                        path: self.relative(path)?,
                        identity: Identity::from_metadata(&path.symlink_metadata()?),
                        removal,
                    };
                    return (self.emit)(Finding::Candidate(Candidate::Directory(item)));
                }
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
        entry: &DirEntry,
        parent_metadata: &EntryMetadata,
        allow_cleanup: bool,
        review: Option<&(ReviewOptions, ReviewFiles)>,
    ) -> Result<()> {
        let build_path =
            (allow_cleanup && build_files::possible_name(Path::new(name))).then(|| entry.path());
        if let Some(path) = &build_path
            && let Some(item) = self.build_file_candidate(dir, path, entry, parent_metadata)?
        {
            return (self.emit)(Finding::Candidate(Candidate::File(item)));
        }
        let Some((options, review)) = review else {
            return Ok(());
        };
        let bytes = entry.metadata()?.len();
        let large = bytes >= options.threshold;
        if !large && !review.matches(dir, name) {
            return Ok(());
        }
        let path = build_path.unwrap_or_else(|| entry.path());
        if allow_cleanup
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

    fn build_file_candidate(
        &mut self,
        dir: &Path,
        path: &Path,
        entry: &DirEntry,
        parent_metadata: &EntryMetadata,
    ) -> Result<Option<FileCandidate>> {
        if EntryMetadata::read(path)?.crosses_from(parent_metadata)? {
            return Ok(None);
        }
        let Some(hint) = build_files::recognize(path, &self.scope.root) else {
            return Ok(None);
        };
        if removal::protection_during_scan(&mut self.verified, dir, path).is_some() {
            return Ok(None);
        }
        let metadata = entry.metadata()?;
        Ok(Some(FileCandidate {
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
        if compression::reserved(path) || present(&destination)? {
            return Ok(None);
        }
        if EntryMetadata::read(path)?.crosses_from(parent_metadata)? {
            return Ok(None);
        }
        let Some(stamp) = Stamp::read(path)? else {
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
        for registration in checkouts {
            let path = &registration.path;
            if self.seen_checkouts.contains(path) || !self.scope.checkout_route(path) {
                continue;
            }
            match worktrees::inspect_registered(
                &self.scope.root,
                dir,
                &registration,
                self.scope.worktree_cutoff,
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
