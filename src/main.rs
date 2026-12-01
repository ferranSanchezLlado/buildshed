//! Find rebuildable project outputs before archiving a source tree.
//!
//! # Examples
//! ```sh
//! purgo                              # Preview the current directory
//! purgo scan ~/projects --large-mib 100
//! purgo scan ~/projects --json       # Emit the read-only preview as JSON
//! purgo scan ~/projects --worktrees  # Also consider whole linked checkouts
//! purgo clean ~/projects             # Rescan and permanently delete eligible outputs
//! ```
//!
//! # Reading a preview
//! | Label | Meaning |
//! |---|---|
//! | `CANDIDATE` | Recognized output; the hint explains how to rebuild it. |
//! | `WORKTREE` | Eligible linked checkout; removing it keeps its branch. |
//! | `PROTECTED` | Kept for the first reason shown in brackets. |
//! | `REVIEW` | Informational only; the entry does not authorize removal. |
//!
//! Sizes are logical bytes, not estimates of disk space reclaimed.
//!
//! # Keeping local changes
//! Put `.archive-clean-keep` in a project to protect its subtree, or inside
//! an output (e.g. `node_modules`) to keep the whole candidate. Stop writers
//! before cleaning: revalidation and deletion are not atomic.
//!
//! # Extending purgo
//! Add output signatures to [`rules`], review hints to [`rules::review`], and
//! new reasons to keep an output to [`protection::Protection`].
//!
mod boundary;
mod protection;
mod recovery;
mod relative_path;
mod removal;
mod rules;
mod scan;
mod tree;
mod vcs;
mod worktrees;

use clap::{Args, Parser, Subcommand};
use std::{
    io,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MANIFEST: &str = "archive-clean-recovery.json";

/// Count a dangling symlink as present; propagate lookup errors other than `NotFound`.
fn present(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[derive(Parser)]
#[command(
    version,
    about = "Prepare source trees for archiving (default: preview the current directory)"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// Preview recognizable build outputs and flag large files for review.
    Scan {
        #[command(flatten)]
        args: ScanArgs,
        /// Emit one JSON object per line, ending with a summary.
        #[arg(long)]
        json: bool,
    },
    /// Permanently delete recognized outputs. Use `scan` for a read-only preview.
    Clean(ScanArgs),
    /// Recover an existing quarantine created by an older version.
    Restore { quarantine: PathBuf },
}

#[derive(Args)]
struct ScanArgs {
    #[arg(default_value = ".")]
    root: PathBuf,
    /// Minimum size in MiB for large-file review.
    #[arg(long, default_value_t = 50)]
    large_mib: u64,
    /// Include clean, branch-backed Git linked checkouts under ROOT.
    #[arg(long)]
    worktrees: bool,
}

/// Dispatch the requested action, defaulting to a preview of the current directory.
fn main() -> Result<()> {
    match Cli::parse().command {
        Some(Action::Clean(args)) => {
            scan::scan(&args.root, args.large_mib, args.worktrees, false)?.delete()
        }
        Some(Action::Restore { quarantine }) => recovery::restore(&quarantine),
        Some(Action::Scan { args, json }) => {
            scan::scan(&args.root, args.large_mib, args.worktrees, json)?;
            Ok(())
        }
        None => scan::scan(Path::new("."), 50, false, false).map(|_| ()),
    }
}
