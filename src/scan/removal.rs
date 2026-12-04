//! Whether a recognized directory may be removed, and its removal.
//!
//! Discovery calls [`inspect`]; cleanup calls [`Removal::apply`], which repeats
//! the same checks on the live tree. A repository state that cannot be verified
//! protects the candidate.

use crate::protection::{self, Cutoff, Protection};
use crate::{
    Result,
    fs::{
        contains_working_directory,
        tree::{Measurement, TreeKind, tree_size},
        unreadable,
    },
    rules::{self, ToolFilter},
    vcs,
};
use std::{fs, path::Path};

pub(crate) enum Decision {
    /// Not a recognized output.
    Unrecognized,
    /// The output of a tool that `--only` did not select.
    Unselected,
    Protected(Protection),
    Eligible(Removal),
}

/// A recognized, measured output, kept so cleanup can confirm nothing changed.
pub(crate) struct Removal {
    /// Logical bytes measured during discovery.
    pub(crate) bytes: u64,
    rule: rules::Recognized,
}

/// Recognize `path`, then check protection and measure it if `tools` selects it.
pub(crate) fn inspect(
    root: &Path,
    path: &Path,
    verified: &mut vcs::VerifiedWorktrees,
    tools: &ToolFilter,
    cutoff: Cutoff,
) -> Result<Decision> {
    let Some(parent) = path.parent() else {
        return Ok(Decision::Unrecognized);
    };
    let rule = match rules::recognize(path, root) {
        Ok(Some(rule)) => rule,
        Ok(None) => return Ok(Decision::Unrecognized),
        Err(error) => {
            return match error.downcast_ref::<std::io::Error>() {
                Some(error) if unreadable(error) => Ok(Decision::Protected(Protection::Unreadable)),
                _ => Err(format!("{path:?}: {error}").into()),
            };
        }
    };
    if !tools.selects(rule.tool) {
        return Ok(Decision::Unselected);
    }
    if let Some(reason) = rule.rule.protection {
        return Ok(Decision::Protected(reason));
    }
    if contains_working_directory(path)? {
        return Ok(Decision::Protected(Protection::WorkingDirectory));
    }
    if let Some(reason) = protection_during_scan(verified, parent, path) {
        return Ok(Decision::Protected(reason));
    }
    Ok(match tree_size(path, tree_kind(&rule))? {
        Measurement::Bytes(size) => match protection::staleness(size.newest, cutoff) {
            Some(reason) => Decision::Protected(reason),
            None => Decision::Eligible(Removal {
                bytes: size.bytes,
                rule,
            }),
        },
        Measurement::Protected(reason) => Decision::Protected(reason),
    })
}

/// Treat a VCS query that fails as a protection, so one unreadable repository
/// does not abort the whole scan.
pub(crate) fn protection_during_scan(
    verified: &mut vcs::VerifiedWorktrees,
    parent: &Path,
    path: &Path,
) -> Option<Protection> {
    verified
        .protection(parent, path)
        .unwrap_or(Some(Protection::VersionControlMetadata))
}

fn tree_kind(rule: &rules::Recognized) -> TreeKind {
    match rule.rule.nested_projects {
        rules::NestedProjectPolicy::Protect => TreeKind::BuildOutput,
        rules::NestedProjectPolicy::IncludeContents => TreeKind::Contents,
    }
}

impl Removal {
    /// The rebuild command shown beside the candidate.
    pub(crate) fn hint(&self) -> &'static str {
        self.rule.rule.hint
    }

    /// Revalidate against the live tree, then delete it.
    ///
    /// # Errors
    /// Fails if the rule, VCS protection, size, or age changed, or if removal
    /// fails; a failed removal may be partial.
    pub(crate) fn apply(&self, root: &Path, path: &Path, cutoff: Cutoff) -> Result<()> {
        if contains_working_directory(path)? || !self.unchanged(root, path, cutoff)? {
            return Err(format!("candidate changed or is no longer eligible: {path:?}").into());
        }
        fs::remove_dir_all(path).map_err(|error| {
            format!("artifact removal may be partial; some contents may already have been deleted at {path:?}: {error}").into()
        })
    }

    /// Whether the rule and size still match. A new protection or a recent
    /// modification is an error that names the reason.
    fn unchanged(&self, root: &Path, path: &Path, cutoff: Cutoff) -> Result<bool> {
        let parent = path.parent().ok_or("missing output parent")?;
        if rules::recognize(path, root)?.as_ref() != Some(&self.rule) {
            return Ok(false);
        }
        // Measure while Git checks the current index and ignore rules; both
        // must succeed before removal.
        std::thread::scope(|scope| {
            let size = std::thread::Builder::new()
                .spawn_scoped(scope, || tree_size(path, tree_kind(&self.rule)))?;
            let protection = vcs::VerifiedWorktrees::default().protection(parent, path)?;
            let bytes = size.join().map_err(|_| "size worker panicked")??;
            let size = match (protection, bytes) {
                (Some(reason), _) | (None, Measurement::Protected(reason)) => {
                    return Err(format!("{path:?}: {reason}").into());
                }
                (None, Measurement::Bytes(size)) => size,
            };
            if let Some(reason) = protection::staleness(size.newest, cutoff) {
                return Err(format!("{path:?}: {reason}").into());
            }
            Ok(size.bytes == self.bytes)
        })
    }
}
