//! Decide whether a recognized directory is eligible and recheck it before removal.
//! Unverifiable repository state protects candidates during discovery.

use crate::protection::Protection;
use crate::{
    Result, rules,
    tree::{Measurement, TreeKind, contains_working_directory, tree_size},
    vcs,
};
use std::{fs, path::Path};

pub(crate) enum Decision {
    /// The directory does not match a removable artifact.
    Unrecognized,
    /// A recognized directory has a protection that prevents cleanup.
    Protected(Protection),
    /// A recognized directory passed inspection and has a measured size.
    Eligible(Removal),
}

#[derive(PartialEq)]
/// A measured removal operation that can be revalidated before application.
pub(crate) struct Removal {
    /// Logical bytes measured for the candidate tree.
    pub bytes: u64,
    rule: rules::Match,
}

/// Identifying detail associated with a removal candidate.
pub(crate) enum Description<'a> {
    Artifact(&'a str),
    Worktree(&'a str),
}

/// Classify a directory and, when recognized, check protection and measure it.
///
/// # Errors
/// Returns an error when recognition, working-directory checks, or measurement fail.
pub(crate) fn inspect(
    root: &Path,
    path: &Path,
    verified: &mut vcs::VerifiedWorktrees,
) -> Result<Decision> {
    let Some(parent) = path.parent() else {
        return Ok(Decision::Unrecognized);
    };
    let Some(rule) = rules::recognize_in_scope(parent, path, root)? else {
        return Ok(Decision::Unrecognized);
    };
    if contains_working_directory(path)? {
        return Ok(Decision::Protected(Protection::WorkingDirectory));
    }
    if let Some(reason) = protection_during_scan(verified, parent, path) {
        return Ok(Decision::Protected(reason));
    }
    Ok(match tree_size(path, tree_kind(&rule))? {
        Measurement::Bytes(bytes) => Decision::Eligible(Removal { bytes, rule }),
        Measurement::Protected(reason) => Decision::Protected(reason),
    })
}

/// Keep candidates whose VCS state cannot be verified without blocking other projects.
pub(crate) fn protection_during_scan(
    verified: &mut vcs::VerifiedWorktrees,
    parent: &Path,
    path: &Path,
) -> Option<Protection> {
    verified
        .protection(parent, path)
        .unwrap_or(Some(Protection::VersionControlMetadata))
}

/// A recognized output blocks cleanup beneath it whether it would be eligible
/// or protected. Checking an ancestor doesn't require sizing its entire tree.
pub(crate) fn blocks_descendants(root: &Path, path: &Path) -> Result<bool> {
    let Some(parent) = path.parent() else {
        return Ok(false);
    };
    Ok(rules::recognize_in_scope(parent, path, root)?.is_some())
}

fn tree_kind(rule: &rules::Match) -> TreeKind {
    match rule.nested_projects {
        rules::NestedProjectPolicy::Protect => TreeKind::BuildOutput,
        rules::NestedProjectPolicy::IncludeContents => TreeKind::Contents,
    }
}

impl Removal {
    /// Confirm the artifact rule, current VCS protection, and measured size are unchanged.
    fn artifact_unchanged(&self, root: &Path, path: &Path) -> Result<bool> {
        let parent = path.parent().ok_or("missing output parent")?;
        if rules::recognize_in_scope(parent, path, root)?.as_ref() != Some(&self.rule) {
            return Ok(false);
        }
        // Remeasure while Git checks the current index and ignore rules.
        // Both reads must finish successfully before removal.
        std::thread::scope(|scope| {
            let size = std::thread::Builder::new()
                .spawn_scoped(scope, || tree_size(path, tree_kind(&self.rule)))?;
            let protection = vcs::VerifiedWorktrees::default().protection(parent, path)?;
            let bytes = size.join().map_err(|_| "size worker panicked")??;
            if let Some(reason) = protection {
                return Err(format!("{path:?}: {reason}").into());
            }
            self.size_unchanged(path, bytes)
        })
    }

    /// Check that a fresh measurement is unprotected and has the recorded size.
    fn size_unchanged(&self, path: &Path, measurement: Measurement) -> Result<bool> {
        match measurement {
            Measurement::Protected(reason) => Err(format!("{path:?}: {reason}").into()),
            Measurement::Bytes(bytes) => Ok(bytes == self.bytes),
        }
    }

    /// Borrow the rebuild hint without choosing an output format.
    pub(crate) fn description(&self) -> Description<'_> {
        Description::Artifact(self.rule.hint)
    }

    /// Revalidate and remove this artifact.
    ///
    /// # Errors
    /// Returns an error if eligibility or size changed, protection is detected,
    /// or removal fails.
    pub(crate) fn apply(&self, root: &Path, path: &Path) -> Result<()> {
        if contains_working_directory(path)? || !self.artifact_unchanged(root, path)? {
            return Err(format!("candidate changed or is no longer eligible: {path:?}").into());
        }
        fs::remove_dir_all(path).map_err(|error| {
            format!("artifact removal may be partial; some contents may already have been deleted at {path:?}: {error}").into()
        })
    }
}
