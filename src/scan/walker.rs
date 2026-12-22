//! Read-only discovery: a depth-first walk that returns findings in name
//! order. Beneath a protected directory only review findings remain.
//!
//! Sibling entries are visited in parallel; collecting their findings in name
//! order keeps the result independent of how the threads ran.
//!
//! The walk never enters an application bundle, and reports a directory it
//! cannot read instead of failing.

use super::{
    display_path,
    plan::{Candidate, CompressionCandidate, DirectoryCandidate, FileCandidate},
    removal::{self, Decision},
    scope::Scope,
};
use crate::{
    Result,
    compression::{self, eligible::Stamp},
    fs::{
        EntryKind, EntryMetadata, Identity, RelativePath,
        list::{Entry, list},
        present, unreadable,
    },
    protection::{self, KEEP_MARKER, Protection},
    rules::file as file_rules,
    rules::review::{self, ReviewFiles},
    rules::{ToolFilter, WORKTREE},
    vcs::{
        VerifiedWorktrees,
        worktrees::{self, Inspection, inspect_registered},
    },
};
use rayon::prelude::*;
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
};

/// Attach `path` to an I/O error so a failed scan names what it could not read.
fn at(path: &Path) -> impl FnOnce(io::Error) -> Box<dyn std::error::Error + Send + Sync> + '_ {
    move |error| format!("{path:?}: {error}").into()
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
pub(super) enum Finding {
    Candidate(Candidate),
    Compression(CompressionCandidate),
    Protected {
        path: PathBuf,
        reason: Protection,
    },
    Review {
        path: PathBuf,
        bytes: u64,
        reason: Protection,
    },
}

/// A finding, or one whose outcome depends on the rest of the walk.
enum Found {
    Finding(Finding),
    /// A registered worktree, which more than one repository may list.
    Registered(PathBuf, Finding),
    /// A nested linked or submodule checkout the walk stopped at.
    SeparateCheckout(PathBuf),
}

type Findings = Result<Vec<Found>>;

/// Settings for review-only and compression findings; absent when cleaning a selection.
#[derive(Clone, Copy)]
pub(super) struct ReviewOptions {
    /// Files at least this large are reviewed and, if enabled, compressed.
    pub(super) threshold: u64,
    pub(super) compress_level: Option<u8>,
}

/// Walk `scope.root` and return its findings. With `allow_cleanup` false (the
/// root is kept or inside a foreign checkout) only review findings remain.
pub(super) fn discover(
    scope: &Scope,
    tools: &ToolFilter,
    root_metadata: &EntryMetadata,
    allow_cleanup: bool,
    review: Option<ReviewOptions>,
) -> Result<Vec<Finding>> {
    let walker = Walker {
        scope,
        tools,
        review,
        verified: VerifiedWorktrees::default(),
    };
    let mut findings = Vec::new();
    let mut registered = HashSet::new();
    let mut separate = Vec::new();
    for found in walker.walk(&scope.root, root_metadata, allow_cleanup)? {
        match found {
            Found::Finding(finding) => findings.push(finding),
            Found::Registered(path, finding) => {
                if registered.insert(path) {
                    findings.push(finding);
                }
            }
            Found::SeparateCheckout(path) => separate.push(path),
        }
    }
    // A checkout reported as a worktree already explains itself.
    separate.retain(|path| !registered.contains(path));
    findings.extend(
        separate
            .iter()
            .map(|path| walker.protection(path, Protection::SeparateCheckout)),
    );
    Ok(findings)
}

struct Walker<'a> {
    scope: &'a Scope,
    tools: &'a ToolFilter,
    review: Option<ReviewOptions>,
    /// Git snapshots reused across the walk.
    verified: VerifiedWorktrees,
}

impl Walker<'_> {
    /// Visit the entries of `dir`. A nested linked checkout or Git
    /// administrative directory is skipped whole; an unreadable one is protected.
    fn walk(&self, dir: &Path, metadata: &EntryMetadata, mut allow_cleanup: bool) -> Findings {
        let entries = list(dir).and_then(|entries| {
            Ok((!protection::holds_git_data(dir, &entries)?).then_some(entries))
        });
        let mut entries = match entries {
            Ok(Some(entries)) => entries,
            Ok(None) => return Ok(Vec::new()),
            Err(error) if unreadable(&error) => {
                return Ok(self.protected(dir, Protection::Unreadable));
            }
            Err(error) => return Err(at(dir)(error)),
        };
        let is_directory =
            |entry: &Entry| matches!(&entry.metadata, Ok(found) if found.kind.is_dir());
        let is_main_project = match entries.iter().find(|entry| entry.name == ".git") {
            Some(entry) if is_directory(entry) => true,
            Some(_) if dir != self.scope.root => {
                return Ok(allow_cleanup
                    .then(|| Found::SeparateCheckout(dir.to_owned()))
                    .into_iter()
                    .collect());
            }
            Some(_) if self.scope.checkout.is_none() => return Ok(Vec::new()),
            _ => false,
        };
        let mut findings = Vec::new();
        if allow_cleanup
            && entries
                .iter()
                .any(|entry| entry.name.eq_ignore_ascii_case(KEEP_MARKER))
        {
            findings = self.protected(dir, Protection::KeepMarker);
            allow_cleanup = false;
        }
        if !allow_cleanup && self.review.is_none() {
            return Ok(findings);
        }
        entries.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        let review = self.review.map(|options| {
            let files =
                review::for_directory(dir, entries.iter().map(|entry| entry.name.as_os_str()));
            (options, files)
        });
        // Git confirms the project while its entries are visited; if it cannot,
        // whatever they turned up is dropped.
        let (project, visited) = rayon::join(
            || {
                if is_main_project && allow_cleanup {
                    self.visit_project(dir)
                } else {
                    Ok(Some(Vec::new()))
                }
            },
            || {
                entries
                    .into_par_iter()
                    .filter(|entry| !protection::metadata_name(&entry.name))
                    .map(|entry| self.visit(dir, entry, metadata, allow_cleanup, review.as_ref()))
                    .collect::<Vec<Findings>>()
            },
        );
        if is_main_project {
            self.verified.forget(dir);
        }
        let Some(worktrees) = project? else {
            return Ok(self.protected(dir, Protection::VersionControlMetadata));
        };
        findings.extend(worktrees);
        for found in visited {
            findings.extend(found?);
        }
        Ok(findings)
    }

    fn visit(
        &self,
        dir: &Path,
        entry: Entry,
        parent_metadata: &EntryMetadata,
        allow_cleanup: bool,
        review: Option<&(ReviewOptions, ReviewFiles)>,
    ) -> Findings {
        let path = dir.join(&entry.name);
        let metadata = match entry.metadata {
            Ok(metadata) => metadata,
            Err(error) if unreadable(&error) => {
                return Ok(self.protected(&path, Protection::Unreadable));
            }
            Err(error) => return Err(at(&path)(error)),
        };
        let crosses = metadata.crosses_from(parent_metadata);
        match metadata.kind {
            EntryKind::Directory if !crosses => {
                self.visit_directory(&path, &metadata, allow_cleanup)
            }
            EntryKind::File(bytes) => Ok(self
                .visit_file(dir, &path, bytes, allow_cleanup && !crosses, review)?
                .map(Found::Finding)
                .into_iter()
                .collect()),
            _ => Ok(Vec::new()),
        }
    }

    fn visit_directory(
        &self,
        path: &Path,
        metadata: &EntryMetadata,
        allow_cleanup: bool,
    ) -> Findings {
        // A bundle is sealed by its signature and never entered. Recognized
        // outputs that contain built bundles were matched before descending.
        if protection::application_bundle(path) {
            return Ok(self.protected(path, Protection::ApplicationBundle));
        }
        if allow_cleanup {
            let decision = removal::inspect(
                &self.scope.root,
                path,
                &self.verified,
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
                    let candidate = Candidate::Directory(item);
                    return Ok(vec![Found::Finding(Finding::Candidate(candidate))]);
                }
                // A recognized output is generated content: whether it is kept
                // or merely unselected, nothing inside it is a candidate, and
                // reviewing its files would only list build artifacts.
                Decision::Protected(reason) => return Ok(self.protected(path, reason)),
                Decision::Unselected => return Ok(Vec::new()),
                Decision::Unrecognized => (),
            }
        }
        self.walk(path, metadata, allow_cleanup)
    }

    fn visit_file(
        &self,
        dir: &Path,
        path: &Path,
        bytes: u64,
        allow_cleanup: bool,
        review: Option<&(ReviewOptions, ReviewFiles)>,
    ) -> Result<Option<Finding>> {
        let name = path.file_name().unwrap_or_default();
        let mut compressible = allow_cleanup;
        if allow_cleanup && file_rules::possible_name(Path::new(name)) {
            match self.generated_file(dir, path)? {
                FileDecision::Eligible(item) => {
                    return Ok(Some(Finding::Candidate(Candidate::File(item))));
                }
                FileDecision::Protected(reason) => {
                    return Ok(Some(self.protection(path, reason)));
                }
                // A generated file of another tool is not the user's data to archive.
                FileDecision::Unselected => compressible = false,
                FileDecision::Other => (),
            }
        }
        let Some((options, review)) = review else {
            return Ok(None);
        };
        let large = bytes >= options.threshold;
        if !large && !review.matches(dir, name) {
            return Ok(None);
        }
        let reason = match options.compress_level {
            _ if !large => Protection::LooksGenerated,
            Some(_) if !compressible => Protection::ExcludedFromCleanup,
            Some(level) if bytes != 0 => match self.compression_stamp(dir, path) {
                Ok(stamp) => {
                    return Ok(Some(Finding::Compression(CompressionCandidate {
                        path: self.relative(path)?,
                        stamp,
                        level,
                    })));
                }
                Err(reason) => reason,
            },
            _ => Protection::LargeFile,
        };
        Ok(Some(Finding::Review {
            path: path.strip_prefix(&self.scope.root)?.to_owned(),
            bytes,
            reason,
        }))
    }

    /// Classify a file whose name suggests a generated build file.
    fn generated_file(&self, dir: &Path, path: &Path) -> Result<FileDecision> {
        let Some(hint) = file_rules::recognize(path, &self.scope.root) else {
            return Ok(FileDecision::Other);
        };
        if !self.tools.selects(hint.tool()) {
            return Ok(FileDecision::Unselected);
        }
        if removal::protection_during_scan(&self.verified, dir, path).is_some() {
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

    /// The stamp of a file to compress, or why it is only reviewed. Both the
    /// source and destination names must be eligible in every enclosing repository.
    fn compression_stamp(&self, dir: &Path, path: &Path) -> std::result::Result<Stamp, Protection> {
        let destination = compression::destination(path);
        // The stamp taken below holds the same time, so cleanup need not ask again.
        let recent = path
            .symlink_metadata()
            .and_then(|metadata| metadata.modified())
            .map_or(true, |modified| self.scope.cutoff.is_recent(modified));
        if recent {
            return Err(Protection::RecentlyModified);
        }
        if compression::reserved(path) {
            return Err(Protection::AlreadyArchived);
        }
        if present(&destination).unwrap_or(true) {
            return Err(Protection::ArchiveNameUnavailable);
        }
        let Ok(Some(stamp)) = Stamp::read(path) else {
            return Err(Protection::UnsupportedMetadata);
        };
        if let Some(reason) = removal::protection_during_scan(&self.verified, dir, path) {
            return Err(reason);
        }
        if removal::protection_during_scan(&self.verified, dir, &destination).is_some() {
            return Err(Protection::ArchiveNotIgnored);
        }
        Ok(stamp)
    }

    /// Inspect the linked worktrees registered in the main repository `owner`,
    /// or return `None` if Git does not confirm it as one.
    fn visit_project(&self, owner: &Path) -> Result<Option<Vec<Found>>> {
        let Some(checkouts) = worktrees::checkouts(owner)? else {
            return Ok(None);
        };
        // The project check above applies even if worktrees are not selected.
        if !self.tools.selects(WORKTREE) {
            return Ok(Some(Vec::new()));
        }
        let inspected: Vec<Result<Option<Found>>> = checkouts
            .par_iter()
            .map(|registration| {
                let path = &registration.path;
                if !self.scope.checkout_route(path) {
                    return Ok(None);
                }
                let Scope { root, cutoff, .. } = self.scope;
                let finding = match inspect_registered(root, owner, registration, *cutoff)? {
                    Inspection::Eligible(item) => Finding::Candidate(Candidate::Worktree(item)),
                    Inspection::Protected(reason) => self.protection(path, reason),
                    Inspection::Retained => return Ok(None),
                };
                Ok(Some(Found::Registered(path.clone(), finding)))
            })
            .collect();
        let found: Findings = inspected
            .into_iter()
            .filter_map(Result::transpose)
            .collect();
        found.map(Some)
    }

    fn protected(&self, path: &Path, reason: Protection) -> Vec<Found> {
        vec![Found::Finding(self.protection(path, reason))]
    }

    fn protection(&self, path: &Path, reason: Protection) -> Finding {
        let path = if path == self.scope.root {
            Path::new(".")
        } else {
            display_path(&self.scope.root, path)
        };
        Finding::Protected {
            path: path.to_owned(),
            reason,
        }
    }

    fn relative(&self, path: &Path) -> Result<RelativePath> {
        Ok(RelativePath::try_from(
            path.strip_prefix(&self.scope.root)?.to_owned(),
        )?)
    }
}
