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

pub(crate) use self::plan::Plan;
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

/// Print a preview and return the plan. With a `selection` of exact preview
/// paths, keep only those candidates and skip review and compression.
pub(crate) fn scan(root: &Path, options: &Options, selection: Option<&[PathBuf]>) -> Result<Plan> {
    let compress_level = options.compress_level.filter(|_| selection.is_none());
    if compress_level.is_some()
        && !cfg!(any(
            target_os = "macos",
            target_os = "linux",
            target_os = "windows"
        ))
    {
        return Err("large-file compression is unsupported on this platform".into());
    }

    let tools = rules::ToolFilter::new(&options.only);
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
    let allow_cleanup = !inherited_keep && !scope::inside_opaque_checkout(parent)?;
    let scope = Scope {
        linked_root: if allow_cleanup {
            worktrees::linked_root(&root)?
        } else {
            None
        },
        root,
        cutoff: protection::Cutoff::new(options.older_than),
    };

    let review = selection.is_none().then_some(ReviewOptions {
        threshold: options.large,
        compress_level,
    });
    let mut candidates = Vec::new();
    let mut compressions = Vec::new();
    let mut preview = Preview::default();
    if inherited_keep {
        preview
            .protected
            .push((PathBuf::from("."), Protection::KeepMarker));
    }
    walker::discover(
        &scope,
        &tools,
        &root_metadata,
        allow_cleanup,
        review,
        |finding| {
            match finding {
                Finding::Candidate(item) => candidates.push(item),
                Finding::Compression(item) => compressions.push(item),
                Finding::Protected { path, reason } => {
                    preview.protected.push((path.to_owned(), reason));
                }
                Finding::Review { path, bytes } => preview.reviews.push((path.to_owned(), bytes)),
            }
            Ok(())
        },
    )?;
    let mut plan = Plan {
        scope,
        candidates,
        compressions,
        compression_enabled: compress_level.is_some(),
    };
    if let Some(paths) = selection {
        plan = plan.select(paths, given_root.as_deref())?;
    }
    Reporter::new(std::io::stdout().lock(), options.json, options.verbose).preview(
        &plan,
        &preview,
        options.older_than,
    )?;
    Ok(plan)
}
