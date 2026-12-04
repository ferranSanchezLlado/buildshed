//! Why a path stays: the [`Protection`] reasons shown in previews and cleanup
//! errors, and the keep-marker, metadata, and age checks that find them.

use crate::{Result, fs::present, vcs::OTHER_VCS};
use std::{
    ffi::OsStr,
    fmt, io,
    path::Path,
    time::{Duration, SystemTime},
};

/// Marker name that protects a directory and its descendants from cleanup.
pub(crate) const KEEP_MARKER: &str = ".purgokeep";

/// The `--older-than` boundary: anything modified at or after it is recent.
///
/// A zero age disables the check entirely, so even files with future
/// timestamps (clock skew, extracted archives) can be cleaned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cutoff(Option<SystemTime>);

impl Cutoff {
    /// The boundary `age` before now.
    pub(crate) fn new(age: Duration) -> Self {
        Self((!age.is_zero()).then(|| {
            SystemTime::now()
                .checked_sub(age)
                .unwrap_or(SystemTime::UNIX_EPOCH)
        }))
    }

    /// Whether `modified` falls inside the protected window.
    pub(crate) fn is_recent(self, modified: SystemTime) -> bool {
        self.0.is_some_and(|cutoff| modified >= cutoff)
    }
}

/// An output whose newest modification is recent stays.
pub(crate) fn staleness(newest: SystemTime, cutoff: Cutoff) -> Option<Protection> {
    cutoff
        .is_recent(newest)
        .then_some(Protection::RecentlyModified)
}

/// Reports whether `path` or any ancestor contains the keep marker.
pub(crate) fn kept_by_ancestor(path: &Path) -> io::Result<bool> {
    for ancestor in path.ancestors() {
        if present(&ancestor.join(KEEP_MARKER))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Returns whether a name identifies version-control administrative metadata.
pub(crate) fn metadata_name(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case(".git")
        || OTHER_VCS
            .iter()
            .any(|marker| name.eq_ignore_ascii_case(marker))
}

/// Reports whether `dir` contains Git administrative data.
pub(crate) fn administrative_dir(dir: &Path) -> io::Result<bool> {
    Ok(present(&dir.join("HEAD"))?
        && present(&dir.join("objects"))?
        && (present(&dir.join("refs"))? || present(&dir.join("reftable"))?))
}

/// Rejects scan roots located inside repository metadata.
pub(crate) fn check_scan_root(root: &Path) -> Result<()> {
    for ancestor in root.ancestors() {
        if ancestor.file_name().is_some_and(metadata_name)
            || (ancestor != root && administrative_dir(ancestor)?)
        {
            return Err(
                format!("refusing to scan inside repository metadata: {ancestor:?}").into(),
            );
        }
    }
    Ok(())
}

/// A check succeeded and found a reason to keep the candidate. A check that
/// couldn't run still returns an error through its normal `Result` path.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Protection {
    KeepMarker,
    WorkingDirectory,
    TrackedFiles,
    NotIgnored,
    NonGitRepository,
    GitAdministrativeDirectory,
    NotDirectory,
    VersionControlMetadata,
    ProjectManifest,
    FilesystemBoundary,
    InvalidWorktreePointer,
    SpecialEntry,
    UnexpectedEntry,
    RecentlyModified,
}

impl fmt::Display for Protection {
    /// Render the reason shown in preview brackets and cleanup errors.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::KeepMarker => "keep marker",
            Self::WorkingDirectory => "contains the current working directory",
            Self::TrackedFiles => "contains tracked files",
            Self::NotIgnored => "not ignored by Git",
            Self::NonGitRepository => "inside a non-Git version control repository",
            Self::GitAdministrativeDirectory => "contains a Git administrative directory",
            Self::NotDirectory => "candidate is not a directory",
            Self::VersionControlMetadata => "contains version control metadata",
            Self::ProjectManifest => "contains a project manifest",
            Self::FilesystemBoundary => "crosses a mount or filesystem boundary",
            Self::InvalidWorktreePointer => "worktree .git is not a regular file",
            Self::SpecialEntry => "contains a special filesystem entry",
            Self::UnexpectedEntry => "contains an entry its tool does not create",
            Self::RecentlyModified => "modified within --older-than",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_age_disables_the_cutoff_even_for_future_times() {
        let future = SystemTime::now() + Duration::from_secs(3600);
        assert!(!Cutoff::new(Duration::ZERO).is_recent(future));
        assert!(Cutoff::new(Duration::from_secs(60)).is_recent(future));
        assert!(!Cutoff::new(Duration::from_secs(60)).is_recent(SystemTime::UNIX_EPOCH));
    }
}
