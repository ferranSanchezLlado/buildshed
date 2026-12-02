//! Decide whether a recognized directory is eligible and recheck it before removal.
//! [`Decision::Protected`] records a successful check that found a blocker;
//! a failed check propagates as an error.

use crate::protection::Protection;
use crate::{
    Result, rules,
    tree::{Measurement, TreeKind, contains_working_directory, tree_size},
    vcs, worktrees,
};
use std::{fs, path::Path};

pub(crate) enum Decision {
    /// The directory does not match a removable artifact or checkout.
    Unrecognized,
    /// A recognized directory has a protection that prevents cleanup.
    Protected(Protection),
    /// A recognized directory passed inspection and has a measured size.
    Eligible(Removal),
}

/// The operation selected for an eligible directory.
#[derive(PartialEq)]
enum Action {
    /// Remove a recognized build artifact.
    Artifact(rules::Match),
    /// Remove a verified linked worktree.
    Worktree(worktrees::Candidate),
}

#[derive(PartialEq)]
/// A measured removal operation that can be revalidated before application.
pub(crate) struct Removal {
    /// Logical bytes measured for the candidate tree.
    pub bytes: u64,
    /// Removal operation to revalidate and perform.
    action: Action,
}

/// Identifying detail associated with a removal candidate.
pub(crate) enum Description<'a> {
    Artifact(&'a str),
    Worktree(&'a str),
}

/// Classify a directory and, when recognized, check protection and measure it.
///
/// # Errors
/// Returns an error when recognition, protection checks, or measurement fail.
pub(crate) fn inspect(
    root: &Path,
    path: &Path,
    include_worktrees: bool,
    verified: &mut vcs::VerifiedWorktrees,
) -> Result<Decision> {
    if include_worktrees && let Some(checkout) = worktrees::removable(root, path)? {
        return measure(path, Action::Worktree(checkout));
    }
    let Some(parent) = path.parent() else {
        return Ok(Decision::Unrecognized);
    };
    let Some(rule) = rules::recognize_in_scope(parent, path, root)? else {
        return Ok(Decision::Unrecognized);
    };
    if contains_working_directory(path)? {
        return Ok(Decision::Protected(Protection::WorkingDirectory));
    }
    if let Some(reason) = verified.protection(parent, path)? {
        return Ok(Decision::Protected(reason));
    }
    measure(path, Action::Artifact(rule))
}

/// A recognized output blocks cleanup beneath it whether it would be eligible
/// or protected. Checking an ancestor doesn't require sizing its entire tree.
pub(crate) fn blocks_descendants(
    root: &Path,
    path: &Path,
    include_worktrees: bool,
) -> Result<bool> {
    if let Some(parent) = path.parent()
        && rules::recognize_in_scope(parent, path, root)?.is_some()
    {
        return Ok(true);
    }
    Ok(include_worktrees && worktrees::removable(root, path)?.is_some())
}

/// Measure a candidate using the policy for its removal action.
fn measure(path: &Path, action: Action) -> Result<Decision> {
    let bytes = tree_size(path, action.tree_kind())?;
    Ok(match bytes {
        Measurement::Bytes(bytes) => Decision::Eligible(Removal { bytes, action }),
        Measurement::Protected(reason) => Decision::Protected(reason),
    })
}

impl Action {
    /// Select the tree measurement policy for this removal action.
    fn tree_kind(&self) -> TreeKind {
        match self {
            Action::Worktree(_) => TreeKind::LinkedCheckoutRoot,
            Action::Artifact(rule) => match rule.nested_projects {
                rules::NestedProjectPolicy::Protect => TreeKind::BuildOutput,
                rules::NestedProjectPolicy::IncludeContents => TreeKind::Contents,
            },
        }
    }
}

impl Removal {
    /// Confirm the artifact rule, current VCS protection, and measured size are unchanged.
    fn artifact_unchanged(&self, root: &Path, path: &Path, rule: &rules::Match) -> Result<bool> {
        let parent = path.parent().ok_or("missing output parent")?;
        if rules::recognize_in_scope(parent, path, root)?.as_ref() != Some(rule) {
            return Ok(false);
        }
        // Remeasure while Git checks the current index and ignore rules.
        // Both reads must finish successfully before removal.
        std::thread::scope(|scope| {
            let size = std::thread::Builder::new()
                .spawn_scoped(scope, || tree_size(path, self.action.tree_kind()))?;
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

    /// Borrow the rebuild hint or branch name without choosing an output format.
    pub(crate) fn description(&self) -> Description<'_> {
        match &self.action {
            Action::Artifact(rule) => Description::Artifact(rule.hint),
            Action::Worktree(checkout) => Description::Worktree(&checkout.branch),
        }
    }

    /// Revalidate and remove this artifact or linked checkout.
    ///
    /// # Errors
    /// Returns an error if eligibility or size changed, protection is detected,
    /// or removal fails.
    pub(crate) fn apply(&self, root: &Path, path: &Path) -> Result<()> {
        match &self.action {
            Action::Artifact(rule) => {
                if contains_working_directory(path)?
                    || !self.artifact_unchanged(root, path, rule)?
                {
                    return Err(
                        format!("candidate changed or is no longer eligible: {path:?}").into(),
                    );
                }
                fs::remove_dir_all(path).map_err(|error| {
                format!("artifact removal may be partial; some contents may already have been deleted at {path:?}: {error}").into()
                })
            }
            Action::Worktree(checkout) => {
                if !self.size_unchanged(path, tree_size(path, TreeKind::LinkedCheckoutRoot)?)? {
                    return Err(
                        format!("worktree contents changed or are protected: {path:?}").into(),
                    );
                }
                worktrees::remove(root, path, checkout)
            }
        }
    }
}
