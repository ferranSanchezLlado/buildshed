//! Read-only discovery: a depth-first walk that returns findings in name
//! order. Beneath a protected directory only review findings remain.
//!
//! Sibling entries are visited in parallel; collecting their findings in name
//! order keeps the result independent of how the threads ran.
//!
//! The walk never enters an application bundle, and reports a directory it
//! cannot read instead of failing. It enters a linked worktree only if the
//! repository that owns it is in scope.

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
        list::{self, Entry, list, visit},
        present, unreadable,
    },
    log,
    protection::{self, KEEP_MARKER, Protection},
    rules::file as file_rules,
    rules::review::{self, ReviewFiles},
    rules::{self, ToolFilter, WORKTREE},
    vcs::{
        VerifiedWorktrees,
        loose::{Loose, loose},
        worktrees::{self, Inspection, LinkedWorktree, inspect_registered},
    },
};
use rayon::prelude::*;
use std::{
    collections::hash_map::{self, HashMap},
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
    /// The Git directory of a main repository, and its loose objects.
    Pack(PathBuf, Loose),
    Protected {
        path: PathBuf,
        reason: Protection,
        /// Unless nothing measured it.
        bytes: Option<u64>,
    },
    /// A registered worktree that stays, and the repository that owns it.
    Kept {
        path: PathBuf,
        owner: PathBuf,
        reason: Protection,
    },
    Review {
        path: PathBuf,
        bytes: u64,
        reason: Protection,
    },
    /// What a symbolic link points to beneath the root.
    Link(PathBuf),
    /// A linked worktree the walk entered, by absolute path.
    Worktree(PathBuf, LinkedWorktree),
}

impl Finding {
    /// Relative to `root`, or absolute outside it.
    fn path<'a>(&'a self, root: &Path) -> &'a Path {
        match self {
            Self::Candidate(item) => item.path(root),
            Self::Compression(item) => item.path.as_path(),
            Self::Pack(path, _)
            | Self::Protected { path, .. }
            | Self::Kept { path, .. }
            | Self::Review { path, .. }
            | Self::Link(path) => path,
            Self::Worktree(path, _) => display_path(root, path),
        }
    }
}

enum Found {
    Finding(Finding),
    /// What a repository says of a worktree as a whole. More than one may list it.
    Registered(Finding),
}

/// What visiting an entry turned up.
#[derive(Default)]
struct Visited {
    found: Vec<Found>,
    /// Bytes of the files that no finding covers.
    rest: u64,
    /// The outermost directories so far that Git ignores and whose `rest` is large.
    ignored: Vec<Found>,
}

impl From<Vec<Found>> for Visited {
    fn from(found: Vec<Found>) -> Self {
        Self {
            found,
            ..Self::default()
        }
    }
}

impl Visited {
    fn add(&mut self, mut other: Self) {
        self.found.append(&mut other.found);
        self.rest = self.rest.saturating_add(other.rest);
        self.ignored.append(&mut other.ignored);
    }
}

type Findings = Result<Visited>;

/// Settings for review-only and compression findings; absent when cleaning a selection.
#[derive(Clone, Copy)]
pub(super) struct ReviewOptions {
    /// Files at least this large are reviewed, and ignored directories.
    pub(super) threshold: u64,
    /// Files at least this large are compressed, if enabled.
    pub(super) compress_threshold: u64,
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
        verified: VerifiedWorktrees::for_discovery(),
    };
    let root = &scope.root;
    let mut findings = Vec::new();
    let mut inside = Vec::new();
    // Whether each worktree reported as a whole is removable.
    let mut registered = HashMap::new();
    let mut visited = walker.walk(root, list(root), root_metadata, allow_cleanup)?;
    visited.found.append(&mut visited.ignored);
    for found in visited.found {
        match found {
            Found::Finding(finding) => inside.push(finding),
            Found::Registered(finding) => {
                if let hash_map::Entry::Vacant(first) =
                    registered.entry(finding.path(root).to_owned())
                {
                    first.insert(matches!(finding, Finding::Candidate(_)));
                    findings.push(finding);
                }
            }
        }
    }
    // A removable worktree covers everything inside it, and a protected one
    // already explains itself.
    inside.retain(|finding| {
        let path = finding.path(root);
        let removable = |dir| registered.get(dir) == Some(&true);
        !(path.ancestors().any(removable)
            || matches!(finding, Finding::Protected { .. }) && registered.contains_key(path))
    });
    findings.append(&mut inside);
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
    /// Visit the `entries` listed in `dir`. A Git administrative directory is
    /// skipped whole; an unreadable directory, or a checkout that is not a linked
    /// worktree in scope, is protected.
    fn walk(
        &self,
        dir: &Path,
        entries: io::Result<Vec<Entry>>,
        metadata: &EntryMetadata,
        mut allow_cleanup: bool,
    ) -> Findings {
        let entries = entries.and_then(|entries| {
            Ok((!protection::holds_git_data(dir, &entries)?).then_some(entries))
        });
        let mut entries = match entries {
            Ok(Some(entries)) => entries,
            Ok(None) => return Ok(Visited::default()),
            Err(error) if unreadable(&error) => {
                return Ok(self.protected(dir, Protection::Unreadable, None));
            }
            Err(error) => return Err(at(dir)(error)),
        };
        let is_directory =
            |entry: &Entry| matches!(&entry.metadata, Ok(found) if found.kind.is_dir());
        let mut findings = Visited::default();
        let marker = entries.iter().find(|entry| entry.name == ".git");
        let is_checkout = marker.is_some();
        let is_main_project = marker.is_some_and(is_directory);
        if is_checkout && !is_main_project {
            if dir == self.scope.root {
                if self.scope.checkout.is_none() {
                    return Ok(findings);
                }
            } else if !allow_cleanup {
                return Ok(findings);
            } else if let Ok(Some(worktree)) = self.scope.linked_worktree(dir) {
                let entered = Finding::Worktree(dir.to_owned(), worktree);
                findings.found.push(Found::Finding(entered));
            } else {
                return Ok(self.protected(dir, Protection::SeparateCheckout, None));
            }
        }
        let kept = allow_cleanup
            && entries
                .iter()
                .any(|entry| entry.name.eq_ignore_ascii_case(KEEP_MARKER));
        if kept {
            findings = self.protected(dir, Protection::KeepMarker, None);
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
                entries.retain(|entry| {
                    !protection::metadata_name(&entry.name) && entry.name != log::DIR
                });
                visit(&entries, |entry| {
                    self.visit(dir, entry, metadata, allow_cleanup, review.as_ref())
                })
            },
        );
        if is_checkout {
            self.verified.forget(dir);
        }
        let Some(worktrees) = project? else {
            return Ok(self.protected(dir, Protection::VersionControlMetadata, None));
        };
        findings.found.extend(worktrees);
        if is_main_project && allow_cleanup {
            findings.found.extend(self.pack(dir));
        }
        for visited in visited {
            findings.add(visited?);
        }
        if kept {
            // The user knows it.
            findings.ignored.clear();
            findings.rest = 0;
        } else if is_checkout && !is_main_project {
            // Such as one in an ignored `.worktrees/`, which has a row of its own.
            findings.found.append(&mut findings.ignored);
            findings.rest = 0;
        }
        Ok(findings)
    }

    fn visit(
        &self,
        dir: &Path,
        entry: &Entry,
        parent_metadata: &EntryMetadata,
        allow_cleanup: bool,
        review: Option<&(ReviewOptions, ReviewFiles)>,
    ) -> Findings {
        let path = dir.join(&entry.name);
        let metadata = match &entry.metadata {
            Ok(metadata) => metadata,
            Err(error) if unreadable(error) => {
                return Ok(self.protected(&path, Protection::Unreadable, None));
            }
            Err(error) => return Err(format!("{path:?}: {error}").into()),
        };
        let crosses = metadata.crosses_from(parent_metadata);
        match metadata.kind {
            EntryKind::Directory if !crosses => {
                self.visit_directory(&path, metadata, allow_cleanup)
            }
            EntryKind::File(bytes) => {
                let found =
                    self.visit_file(dir, &path, bytes, allow_cleanup && !crosses, review)?;
                Ok(Visited {
                    rest: if found.is_none() { bytes } else { 0 },
                    found: found.map(Found::Finding).into_iter().collect(),
                    ..Visited::default()
                })
            }
            EntryKind::Symlink
                if review.is_some_and(|(options, _)| options.compress_level.is_some()) =>
            {
                let target = path.canonicalize().unwrap_or_default();
                let inside = target.strip_prefix(&self.scope.root).into_iter();
                let links = inside.map(|target| Finding::Link(target.to_owned()));
                Ok(links.map(Found::Finding).collect::<Vec<_>>().into())
            }
            _ => Ok(Visited::default()),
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
            let reason = Protection::ApplicationBundle;
            return Ok(self.protected(path, reason, self.kept_bytes(path, metadata, reason)));
        }
        let entries = list(path);
        if allow_cleanup {
            let decision = removal::inspect(
                &self.scope.root,
                path,
                entries.as_deref().ok(),
                &self.verified,
                self.tools,
                self.scope.cutoff,
                false,
            )?;
            match decision {
                Decision::Eligible(removal) => {
                    let path = self.relative(path)?;
                    let candidate = Candidate::Directory(DirectoryCandidate { path, removal });
                    return Ok(vec![Found::Finding(Finding::Candidate(candidate))].into());
                }
                // A recognized output is generated content: whether it is kept
                // or merely unselected, nothing inside it is a candidate, and
                // reviewing its files would only list build artifacts.
                Decision::Protected(reason, bytes) => {
                    let bytes = bytes.or_else(|| self.kept_bytes(path, metadata, reason));
                    return Ok(self.protected(path, reason, bytes));
                }
                Decision::Unselected => return Ok(Visited::default()),
                Decision::Unrecognized => (),
            }
        }
        let allow_cleanup = allow_cleanup && !rules::installed_package(path);
        let mut visited = self.walk(path, entries, metadata, allow_cleanup)?;
        if self
            .review
            .is_some_and(|options| visited.rest >= options.threshold.max(1))
            && self.verified.ignores(path)
        {
            visited.ignored = vec![Found::Finding(Finding::Review {
                path: path.strip_prefix(&self.scope.root)?.to_owned(),
                bytes: visited.rest,
                reason: Protection::Unrecognized,
            })];
        }
        Ok(visited)
    }

    /// The bytes of a directory that stays for `reason`, for the preview. Git tells of
    /// what it tracks, and the user knows what they marked.
    fn kept_bytes(&self, path: &Path, metadata: &EntryMetadata, reason: Protection) -> Option<u64> {
        let known = matches!(
            reason,
            Protection::TrackedFiles | Protection::KeepMarker | Protection::Unreadable
        );
        (self.review.is_some() && !known).then(|| list::bytes(path, metadata))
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
        if allow_cleanup && file_rules::possible_name(Path::new(name), bytes) {
            match self.generated_file(path)? {
                FileDecision::Eligible(item) => {
                    return Ok(Some(Finding::Candidate(Candidate::File(item))));
                }
                FileDecision::Protected(reason) => {
                    return Ok(Some(self.protection(path, reason, Some(bytes))));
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
        let temporary = compression::temporary(path);
        let listed = large || temporary || review.matches(dir, name);
        let level = options
            .compress_level
            .filter(|_| bytes >= options.compress_threshold.max(1));
        if !listed && level.is_none() {
            return Ok(None);
        }
        let reason = match level {
            _ if temporary => Protection::InterruptedRun,
            Some(_) if !compressible => Protection::ExcludedFromCleanup,
            Some(level) => match self.compression_stamp(path) {
                Ok(stamp) => {
                    return Ok(Some(Finding::Compression(CompressionCandidate {
                        path: self.relative(path)?,
                        stamp,
                        level,
                        exclude: self.verified.undecided(&compression::destination(path)),
                    })));
                }
                Err(reason) => reason,
            },
            None if large => Protection::LargeFile,
            None => Protection::LooksGenerated,
        };
        Ok(listed.then_some(Finding::Review {
            path: path.strip_prefix(&self.scope.root)?.to_owned(),
            bytes,
            reason,
        }))
    }

    /// Classify a file whose name suggests a generated build file.
    fn generated_file(&self, path: &Path) -> Result<FileDecision> {
        let Some(hint) = file_rules::recognize(path, &self.scope.root) else {
            return Ok(FileDecision::Other);
        };
        if !self.tools.selects(hint.tool) {
            return Ok(FileDecision::Unselected);
        }
        if self.verified.protection_during_scan(path).is_some() {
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
    fn compression_stamp(&self, path: &Path) -> std::result::Result<Stamp, Protection> {
        let destination = compression::destination(path);
        if compression::reserved(path) {
            return Err(Protection::AlreadyArchived);
        }
        if present(&destination).unwrap_or(true) {
            return Err(Protection::ArchiveNameUnavailable);
        }
        let Ok(Some(stamp)) = Stamp::read(path) else {
            return Err(Protection::UnsupportedMetadata);
        };
        // Cleanup only accepts the same stamp, so it need not ask again.
        if self.scope.cutoff.is_recent(stamp.modified) {
            return Err(Protection::RecentlyModified);
        }
        if let Some(reason) = self.verified.protection_during_scan(path) {
            return Err(reason);
        }
        match self.verified.protection_during_scan(&destination) {
            None => Ok(stamp),
            // `clean` adds it to `info/exclude`.
            Some(Protection::NotIgnored) if self.verified.undecided(&destination).is_some() => {
                Ok(stamp)
            }
            Some(_) => Err(Protection::ArchiveNotIgnored),
        }
    }

    /// The loose objects of the main repository `owner`, if `clean` packs them.
    fn pack(&self, owner: &Path) -> Option<Found> {
        self.review?.compress_level?;
        let loose = loose(owner, self.scope.cutoff)?;
        let path = display_path(&self.scope.root, owner).join(".git");
        Some(Found::Finding(Finding::Pack(path, loose)))
    }

    /// Inspect the linked worktrees registered in the main repository `owner`,
    /// or return `None` if Git does not confirm it as one.
    fn visit_project(&self, owner: &Path) -> Result<Option<Vec<Found>>> {
        // Git decides whenever this cannot be read.
        if worktrees::never_linked(owner).unwrap_or(false) {
            return Ok(Some(Vec::new()));
        }
        let Some(checkouts) = worktrees::checkouts(owner)? else {
            return Ok(None);
        };
        // The project check above applies even if worktrees are not selected.
        if !self.tools.selects(WORKTREE) {
            return Ok(Some(Vec::new()));
        }
        let inspected: Vec<Result<Option<Found>>> = checkouts
            .par_iter()
            .map(|(path, registration)| {
                let Scope { root, cutoff, .. } = self.scope;
                let inspection = match registration {
                    Some(registration) if self.scope.checkout_route(path) => {
                        inspect_registered(root, owner, registration, *cutoff)?
                    }
                    _ if !worktrees::belongs(owner, path) => Inspection::Retained,
                    // Such as one inside another worktree.
                    Some(_) => Inspection::Protected(Protection::VersionControlMetadata),
                    None => Inspection::Protected(Protection::LockedOrDetached),
                };
                let finding = match inspection {
                    Inspection::Eligible(item) => Finding::Candidate(Candidate::Worktree(item)),
                    Inspection::Protected(reason) => Finding::Kept {
                        path: display_path(root, path).to_owned(),
                        owner: display_path(root, owner).to_owned(),
                        reason,
                    },
                    Inspection::Retained => return Ok(None),
                };
                Ok(Some(Found::Registered(finding)))
            })
            .collect();
        let found: Result<Vec<Found>> = inspected
            .into_iter()
            .filter_map(Result::transpose)
            .collect();
        found.map(Some)
    }

    fn protected(&self, path: &Path, reason: Protection, bytes: Option<u64>) -> Visited {
        vec![Found::Finding(self.protection(path, reason, bytes))].into()
    }

    fn protection(&self, path: &Path, reason: Protection, bytes: Option<u64>) -> Finding {
        let path = if path == self.scope.root {
            Path::new(".")
        } else {
            display_path(&self.scope.root, path)
        };
        Finding::Protected {
            path: path.to_owned(),
            reason,
            bytes,
        }
    }

    fn relative(&self, path: &Path) -> Result<RelativePath> {
        Ok(RelativePath::try_from(
            path.strip_prefix(&self.scope.root)?.to_owned(),
        )?)
    }
}
