//! Discovery builds a [`Plan`] without changing anything; [`Plan::delete`]
//! applies it later, after checking every candidate again.
//!
//! ```text
//!               discovery (read-only)              revalidation (per candidate)
//!  root ──▶ walker ──▶ Plan ──▶ report      Plan ──▶ clean: route, protection,
//!           │          [select]  preview             identity, size, age ──▶ apply
//!           └─ protected / review rows
//! ```
//!
//! Both halves share one [`Scope`]: the canonical root, its Git
//! checkout context, and the `--older-than` cutoff, fixed when the scan starts.

mod clean;
mod plan;
pub(crate) mod removal;
mod report;
mod scope;
#[cfg(test)]
mod tests;
mod walker;

pub(crate) use self::{
    clean::confirm,
    plan::Plan,
    report::{PathRecord, plural},
};
use self::{
    report::{Preview, Reporter},
    scope::Scope,
    walker::{Finding, ReviewOptions},
};
use crate::{
    Result,
    fs::{EntryKind, EntryMetadata},
    protection::{self, Protection},
    rules,
    vcs::worktrees,
};
use std::path::{Path, PathBuf};

/// Scan settings shared by previews and cleanup.
pub(crate) struct Options {
    /// Review files of at least this many bytes; also the compression threshold.
    pub(crate) large: u64,
    /// Keep candidates modified within this long.
    pub(crate) older_than: std::time::Duration,
    /// Opt-in compression level.
    pub(crate) compress_level: Option<u8>,
    /// Emit JSON Lines instead of text.
    pub(crate) json: bool,
    /// Also list protected paths in text output.
    pub(crate) verbose: bool,
    /// Tool names from `--only`; empty selects every tool.
    pub(crate) only: Vec<String>,
}

/// `path` relative to `root`, or unchanged when it lies outside.
fn display_path<'a>(root: &Path, path: &'a Path) -> &'a Path {
    path.strip_prefix(root).unwrap_or(path)
}

/// Narrowed runs only need removal candidates, so skip large-file review.
pub(crate) enum Selection<'a> {
    All,
    Paths(&'a [PathBuf]),
    Reclaim(u64),
}

/// Print a preview and return the exact plan shown.
pub(crate) fn scan(root: &Path, options: &Options, selection: Selection<'_>) -> Result<Plan> {
    let full = matches!(selection, Selection::All);
    let compress_level = options.compress_level.filter(|_| full);
    if compress_level.is_some()
        && !cfg!(any(
            target_os = "macos",
            target_os = "linux",
            target_os = "windows"
        ))
    {
        return Err("large-file compression is unsupported on this platform".into());
    }

    let tools = if matches!(selection, Selection::Reclaim(_)) && options.only.is_empty() {
        rules::ToolFilter::Outputs
    } else {
        rules::ToolFilter::new(&options.only)
    };
    let given_root = std::path::absolute(root).ok();
    let root = root
        .canonicalize()
        .map_err(|error| format!("cannot scan {root:?}: {error}"))?;
    // Below the root an unreadable directory is protected; the root itself must open.
    std::fs::read_dir(&root).map_err(|error| format!("cannot scan {root:?}: {error}"))?;
    protection::check_scan_root(&root)?;
    let root_metadata = EntryMetadata::read(&root)?;
    if !matches!(root_metadata.kind, EntryKind::Directory) {
        return Err(format!("scan root is not a directory: {root:?}").into());
    }
    let parent = root.parent();
    let inherited_keep = parent
        .map(protection::kept_by_ancestor)
        .transpose()?
        .unwrap_or(false);
    // The walk stops at these when it meets them below the root.
    let installed = root
        .ancestors()
        .any(|dir| rules::installed_package(dir) || rules::file(dir, "pyvenv.cfg"));
    let root_protection = if inherited_keep {
        Some(Protection::KeepMarker)
    } else {
        installed.then_some(Protection::InstalledPackage)
    };
    let allow_cleanup = root_protection.is_none() && !scope::inside_opaque_checkout(parent)?;
    let mut scope = Scope {
        checkout: if allow_cleanup {
            worktrees::checkout_root(&root)?
        } else {
            None
        },
        root,
        worktrees: Default::default(),
        cutoff: protection::Cutoff::new(options.older_than),
    };

    let review = full.then_some(ReviewOptions {
        threshold: options.large,
        compress_level,
    });
    let mut candidates = Vec::new();
    let mut compressions = Vec::new();
    let mut preview = Preview::default();
    preview
        .protected
        .extend(root_protection.map(|reason| (PathBuf::from("."), reason)));
    for finding in walker::discover(&scope, &tools, &root_metadata, allow_cleanup, review)? {
        match finding {
            Finding::Candidate(item) => candidates.push(item),
            Finding::Compression(item) => compressions.push(item),
            Finding::Protected { path, reason } => preview.protected.push((path, reason)),
            Finding::Review {
                path,
                bytes,
                reason,
            } => preview.reviews.push((path, bytes, reason)),
            Finding::Worktree(path, worktree) => {
                scope.worktrees.insert(path, worktree);
            }
        }
    }
    let mut plan = Plan {
        scope,
        candidates,
        compressions,
        compression_enabled: compress_level.is_some(),
        json: options.json,
    };
    match selection {
        Selection::All => (),
        Selection::Paths(paths) => plan = plan.select(paths, given_root.as_deref())?,
        Selection::Reclaim(bytes) => plan.reclaim(bytes)?,
    }
    Reporter::new(std::io::stdout().lock(), options.json, options.verbose).preview(
        &plan,
        &preview,
        options.older_than,
    )?;
    Ok(plan)
}
