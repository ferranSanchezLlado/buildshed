//! Reasons to keep a candidate, shared by discovery, cleanup, and CLI reporting.

use std::fmt;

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
    RecoveryManifest,
    GitAdministrativeDirectory,
    NotDirectory,
    VersionControlMetadata,
    ProjectManifest,
    FilesystemBoundary,
    InvalidWorktreePointer,
    SpecialEntry,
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
            Self::RecoveryManifest => "contains a recovery manifest",
            Self::GitAdministrativeDirectory => "contains a Git administrative directory",
            Self::NotDirectory => "candidate is not a directory",
            Self::VersionControlMetadata => "contains version control metadata",
            Self::ProjectManifest => "contains a project manifest",
            Self::FilesystemBoundary => "crosses a mount or filesystem boundary",
            Self::InvalidWorktreePointer => "worktree .git is not a regular file",
            Self::SpecialEntry => "contains a special filesystem entry",
        })
    }
}
