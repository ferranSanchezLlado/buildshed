//! Whether a recognized directory may be removed, and its removal.
//!
//! [`inspect`] is the only definition of eligibility. Discovery calls it, and
//! cleanup calls it again on the live tree through [`Removal::revalidate`],
//! which accepts only the same answer, and then [`remove_tree`]. A repository
//! state that cannot be verified protects the candidate.

use crate::protection::{self, Cutoff, Protection};
use crate::{
    Result,
    fs::{
        EntryMetadata, Identity, contains_working_directory,
        list::{Entry, list},
        tree::{Measurement, TreeKind, listed_size},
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
    /// With its logical bytes, if they were measured before the reason was found.
    Protected(Protection, Option<u64>),
    Eligible(Removal),
}

/// A recognized, measured output, kept so cleanup can confirm nothing changed.
#[derive(PartialEq)]
pub(crate) struct Removal {
    /// Logical bytes measured during discovery.
    pub(crate) bytes: u64,
    rule: rules::Recognized,
    /// Detects a directory replaced after discovery.
    identity: Identity,
}

/// Recognize `path`, then check protection and measure it if `tools` selects it.
/// `entries` lists `path`, unless it could not be read. Discovery goes on past a
/// repository that cannot be queried, which protects; cleanup is `strict` and fails.
pub(crate) fn inspect(
    root: &Path,
    path: &Path,
    entries: Option<&[Entry]>,
    verified: &vcs::VerifiedWorktrees,
    tools: &ToolFilter,
    cutoff: Cutoff,
    strict: bool,
) -> Result<Decision> {
    let rule = match rules::recognize_listed(path, root, entries) {
        Ok(Some(rule)) => rule,
        Ok(None) => return Ok(Decision::Unrecognized),
        Err(error) => {
            return match error.downcast_ref::<std::io::Error>() {
                Some(error) if unreadable(error) => {
                    Ok(Decision::Protected(Protection::Unreadable, None))
                }
                _ => Err(format!("{path:?}: {error}").into()),
            };
        }
    };
    if !tools.selects(rule.tool) {
        return Ok(Decision::Unselected);
    }
    if let Some(reason) = rule.rule.protection {
        return Ok(Decision::Protected(reason, None));
    }
    if contains_working_directory(path)? {
        return Ok(Decision::Protected(Protection::WorkingDirectory, None));
    }
    let kept = if strict {
        verified.protection(path)?
    } else {
        verified.protection_during_scan(path)
    };
    if let Some(reason) = kept {
        return Ok(Decision::Protected(reason, None));
    }
    // Read before the tree, so that a directory put in its place later differs.
    let identity = Identity::from_metadata(&path.symlink_metadata()?);
    let metadata = EntryMetadata::read(path)?;
    if !metadata.kind.is_dir() {
        return Ok(Decision::Protected(Protection::NotDirectory, None));
    }
    let listed;
    let entries = match entries {
        Some(entries) => entries,
        None => match list(path) {
            Ok(entries) => {
                listed = entries;
                &listed
            }
            Err(error) if unreadable(&error) => {
                return Ok(Decision::Protected(Protection::Unreadable, None));
            }
            Err(error) => return Err(format!("{path:?}: {error}").into()),
        },
    };
    let kind = tree_kind(&rule);
    // Any other cache may be a package with documentation.
    if (kind == TreeKind::BuildOutput || path.ends_with("node_modules"))
        && protection::holds_own_file(entries)
    {
        return Ok(Decision::Protected(Protection::OwnFile, None));
    }
    let size = listed_size(path, &metadata, entries, kind)?;
    Ok(match size {
        Measurement::Bytes(size) => match protection::staleness(size.newest, cutoff) {
            Some(reason) => Decision::Protected(reason, Some(size.bytes)),
            None => Decision::Eligible(Removal {
                bytes: size.bytes,
                rule,
                identity,
            }),
        },
        Measurement::Protected(reason) => Decision::Protected(reason, None),
    })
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

    /// Whether its evidence lies in another candidate, which must outlive it.
    pub(crate) fn first(&self) -> bool {
        self.rule.rule.first
    }

    /// [`inspect`] `path` again on the live tree, and accept only the answer that
    /// discovery got. `verified` must not date from discovery, whose Git state
    /// may be out of date.
    ///
    /// # Errors
    /// Fails if the directory, its rule, VCS protection, size, or age changed.
    pub(crate) fn revalidate(
        &self,
        root: &Path,
        path: &Path,
        verified: &vcs::VerifiedWorktrees,
        cutoff: Cutoff,
    ) -> Result<()> {
        match inspect(root, path, None, verified, &ToolFilter::All, cutoff, true)? {
            Decision::Eligible(now) if now == *self => Ok(()),
            Decision::Protected(reason, _) => Err(format!("{path:?}: {reason}").into()),
            _ => Err(format!("candidate changed or is no longer eligible: {path:?}").into()),
        }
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
    let remove = |(name, kind): &(_, _)| {
        let mut flags = AtFlags::empty();
        if *kind == FileType::Directory {
            clear(dir, name);
            flags = AtFlags::REMOVEDIR;
        }
        let _ = unlinkat(dir, name, flags);
    };
    // Waking threads for a few files would take longer.
    if entries.len() < 8 && entries.iter().all(|(_, kind)| *kind != FileType::Directory) {
        entries.iter().for_each(remove);
    } else {
        entries.par_iter().for_each(remove);
    }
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
