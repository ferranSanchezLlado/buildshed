//! Discover and preview cleanup candidates. [`Plan::delete`] applies a plan.

mod build_files;
mod clean;
mod files;
mod plan;
mod projects;
mod report;
#[cfg(test)]
mod tests;
mod walker;

pub(crate) use self::plan::Plan;
use self::{
    projects::ScanScope,
    report::Reporter,
    walker::{Finding, ReviewOptions},
};
use crate::{
    Result,
    fs::{EntryKind, EntryMetadata},
    protection, worktrees,
};
use std::path::{Path, PathBuf};

pub(crate) enum Output<'a> {
    Clean,
    Full { json: bool },
    Largest { json: bool, limit: usize },
    ByDirectory { json: bool },
    Selected(&'a [PathBuf]),
}

fn display_path<'a>(root: &Path, path: &'a Path) -> &'a Path {
    path.strip_prefix(root).unwrap_or(path)
}

/// Print a preview and collect eligible cleanup candidates. `large_mib` affects file
/// review and optional compression eligibility; `older_than_days` controls linked-checkout age.
pub(crate) fn scan(
    root: &Path,
    large_mib: u64,
    older_than_days: u64,
    output: Output<'_>,
    compress_level: Option<u8>,
) -> Result<Plan> {
    let streaming = matches!(output, Output::Full { .. });
    let compress_level = compress_level.filter(|level| streaming && *level != 0);
    if compress_level.is_some()
        && !cfg!(any(
            target_os = "macos",
            target_os = "linux",
            target_os = "windows"
        ))
    {
        return Err("large-file compression is unsupported on this platform".into());
    }

    let root = root.canonicalize()?;
    protection::check_scan_root(&root)?;
    let threshold = large_mib
        .checked_mul(1024 * 1024)
        .ok_or("threshold is too large")?;
    let root_metadata = EntryMetadata::read(&root)?;
    if !matches!(root_metadata.kind, EntryKind::Directory) {
        return Err(format!("scan root is not a directory: {root:?}").into());
    }
    let parent = root.parent();
    let inherited_keep = parent
        .map(protection::kept_by_ancestor)
        .transpose()?
        .unwrap_or(false);
    let allow_cleanup = !inherited_keep && !projects::inside_opaque_checkout(parent)?;
    let scope = ScanScope {
        linked_root: if allow_cleanup {
            worktrees::linked_root(&root)?
        } else {
            None
        },
        root,
        worktree_cutoff: worktrees::cutoff(older_than_days),
    };

    let json = match output {
        Output::Full { json } | Output::Largest { json, .. } | Output::ByDirectory { json } => json,
        Output::Clean | Output::Selected(_) => false,
    };
    let stdout = std::io::stdout();
    let mut reporter = Reporter::new(stdout.lock(), json);
    let review = streaming.then_some(ReviewOptions {
        threshold,
        compress_level,
    });
    let mut candidates = Vec::new();
    let mut compressions = Vec::new();
    walker::discover(
        &scope,
        &root_metadata,
        inherited_keep,
        allow_cleanup,
        review,
        |finding| {
            if streaming {
                reporter.finding(&scope.root, &finding)?;
            }
            match finding {
                Finding::Candidate(item) => candidates.push(item),
                Finding::Compression(item) => compressions.push(item),
                Finding::Protected { .. } | Finding::Review { .. } => (),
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
    if let Output::Selected(paths) = output {
        plan = plan.select(paths)?;
    }
    reporter.finish(&plan, output)?;
    Ok(plan)
}
