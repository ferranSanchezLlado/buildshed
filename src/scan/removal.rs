//! Whether a recognized directory may be removed, and its removal.
//!
//! Discovery calls [`inspect`]; cleanup calls [`Removal::revalidate`], which
//! repeats the same checks on the live tree, and then [`remove_tree`]. A
//! repository state that cannot be verified protects the candidate.

use crate::protection::{self, Cutoff, Protection};
use crate::{
    Result,
    fs::{
        contains_working_directory,
        list::Entry,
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
/// `entries` lists `path`, unless it could not be read.
pub(crate) fn inspect(
    root: &Path,
    path: &Path,
    entries: Option<&[Entry]>,
    verified: &vcs::VerifiedWorktrees,
    tools: &ToolFilter,
    cutoff: Cutoff,
) -> Result<Decision> {
    let Some(parent) = path.parent() else {
        return Ok(Decision::Unrecognized);
    };
    let rule = match rules::recognize_listed(path, root, entries) {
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
    verified: &vcs::VerifiedWorktrees,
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

    /// Check `path` again on the live tree. `verified` must not date from
    /// discovery, whose Git state may be out of date.
    ///
    /// # Errors
    /// Fails if the rule, VCS protection, size, or age changed.
    pub(crate) fn revalidate(
        &self,
        root: &Path,
        path: &Path,
        verified: &vcs::VerifiedWorktrees,
        cutoff: Cutoff,
    ) -> Result<()> {
        let changed = || format!("candidate changed or is no longer eligible: {path:?}");
        let parent = path.parent().ok_or("missing output parent")?;
        if contains_working_directory(path)?
            || rules::recognize(path, root)?.as_ref() != Some(&self.rule)
        {
            return Err(changed().into());
        }
        let refused = |reason| Err(format!("{path:?}: {reason}").into());
        if let Some(reason) = verified.protection(parent, path)? {
            return refused(reason);
        }
        let size = match tree_size(path, tree_kind(&self.rule))? {
            Measurement::Bytes(size) => size,
            Measurement::Protected(reason) => return refused(reason),
        };
        if let Some(reason) = protection::staleness(size.newest, cutoff) {
            return refused(reason);
        }
        if size.bytes != self.bytes {
            return Err(changed().into());
        }
        Ok(())
    }
}

/// Delete the directory `path`, clearing it in parallel where that is possible
/// without following a link.
///
/// # Errors
/// A failed removal may be partial.
pub(crate) fn remove_tree(path: &Path) -> Result<()> {
    #[cfg(unix)]
    clear(rustix::fs::CWD, path);
    fs::remove_dir_all(path).map_err(|error| {
        format!("artifact removal may be partial; some contents may already have been deleted at {path:?}: {error}").into()
    })
}

/// Only a head start: whatever fails here is left for the caller's own
/// removal, which reports the error. Like that removal, this goes through open
/// directories, so a directory replaced by a link meanwhile is never followed.
#[cfg(unix)]
fn clear(parent: impl std::os::fd::AsFd, name: impl rustix::path::Arg) {
    use rayon::prelude::*;
    use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, openat, unlinkat};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let Ok(mut dir) = openat(parent, name, flags, Mode::empty()).and_then(Dir::new) else {
        return;
    };
    let entries: Vec<_> = dir
        .by_ref()
        .flatten()
        .map(|entry| (entry.file_name().to_owned(), entry.file_type()))
        .filter(|(name, _)| ![c".", c".."].contains(&name.as_c_str()))
        .collect();
    let Ok(dir) = dir.fd() else { return };
    entries.par_iter().for_each(|(name, kind)| {
        let mut flags = AtFlags::empty();
        if *kind == FileType::Directory {
            clear(dir, name);
            flags = AtFlags::REMOVEDIR;
        }
        let _ = unlinkat(dir, name, flags);
    });
}

#[cfg(all(test, unix))]
#[test]
fn links_inside_a_removed_tree_are_not_followed() {
    let temp = tempfile::tempdir().unwrap();
    let (tree, outside) = (temp.path().join("tree"), temp.path().join("outside"));
    fs::create_dir_all(tree.join("a/b")).unwrap();
    fs::create_dir_all(outside.join("src")).unwrap();
    std::os::unix::fs::symlink(&outside, tree.join("a/link")).unwrap();
    clear(rustix::fs::CWD, tree.join("a/link"));
    assert!(outside.join("src").exists());
    remove_tree(&tree).unwrap();
    assert!(!tree.exists() && outside.join("src").exists());
}
