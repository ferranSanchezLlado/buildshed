//! Find rebuildable project outputs before archiving a source tree.
//!
//! # Examples
//! ```sh
//! purgo                              # Preview the current directory
//! purgo scan ~/projects --large-mib 100
//! purgo scan ~/projects --json       # Emit the read-only preview as JSON
//! purgo scan ~/projects/app --older-than-days 60  # Keep Git checkouts with activity in the last 60 days
//! purgo scan ~/projects --compress-large=7  # Preview large files to replace with .zst archives
//! purgo unpack archive.zst           # Restore an archive (Linux, macOS, Windows)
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
//! | `COMPRESS` | Opt-in archive attempt; keep the original unless the verified archive is smaller. |
//!
//! Sizes are logical bytes, not estimates of disk space reclaimed.
//!
//! # Keeping local changes
//! Put `.purgokeep` in a project to protect its subtree, or inside
//! an output (e.g. `node_modules`) to keep the whole candidate. Stop writers
//! before cleaning: revalidation and deletion are not atomic.
//!
//! # Extending purgo
//! Add output signatures to [`rules`], review hints to [`rules::review`], and
//! new reasons to keep an output to [`protection::Protection`].
//!
mod boundary;
mod compression;
mod protection;
mod relative_path;
mod removal;
mod rules;
mod scan;
mod tree;
mod unpack;
mod vcs;
mod worktrees;

use clap::{Args, Parser, Subcommand};
use std::{
    io,
    num::NonZeroUsize,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const DEFAULT_WORKTREE_AGE_DAYS: u64 = 7;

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
    /// Preview generated files, caches, and stale registered Git worktrees.
    Scan {
        #[command(flatten)]
        args: ScanArgs,
        /// Emit one JSON object per line, ending with a summary.
        #[arg(long)]
        json: bool,
        /// Show only the N largest verified removal candidates.
        #[arg(long, value_name = "N", conflicts_with = "compress_large")]
        largest: Option<NonZeroUsize>,
    },
    /// Delete verified outputs and stale registered Git worktrees. Preview with `scan`.
    Clean {
        #[command(flatten)]
        args: ScanArgs,
        /// Delete only this exact path from the preview (repeatable).
        #[arg(long, value_name = "PATH", conflicts_with = "compress_large")]
        candidate: Vec<PathBuf>,
    },
    /// Decode a `.zst` archive beside itself without replacing an existing path (Linux/macOS/Windows).
    Unpack { file: PathBuf },
}

#[derive(Args)]
struct ScanArgs {
    #[arg(default_value = ".")]
    root: PathBuf,
    /// Minimum size in MiB for large-file review and optional compression.
    #[arg(long, default_value_t = 50)]
    large_mib: u64,
    /// Minimum age of registered Git worktrees (including external checkouts), in days.
    #[arg(long, default_value_t = DEFAULT_WORKTREE_AGE_DAYS)]
    older_than_days: u64,
    /// Replace eligible large files with .zst archives (Linux/macOS/Windows; 1–10, default 3, 0 disables).
    #[arg(long, value_name = "LEVEL", num_args = 0..=1, require_equals = true, default_missing_value = "3", value_parser = clap::value_parser!(u8).range(0..=10))]
    compress_large: Option<u8>,
}

impl ScanArgs {
    fn scan(&self, output: scan::Output<'_>) -> Result<scan::Plan> {
        scan::scan(
            &self.root,
            self.large_mib,
            self.older_than_days,
            output,
            self.compress_large,
        )
    }
}

/// Dispatch the requested action, defaulting to a preview of the current directory.
fn main() -> Result<()> {
    let text = scan::Output::Full { json: false };
    match Cli::parse().command {
        Some(Action::Clean { args, candidate }) => {
            let output = if candidate.is_empty() {
                text
            } else {
                scan::Output::Selected(&candidate)
            };
            args.scan(output)?.delete()
        }
        Some(Action::Unpack { file }) => unpack::unpack(&file),
        Some(Action::Scan {
            args,
            json,
            largest,
        }) => {
            let output = match largest {
                Some(limit) => scan::Output::Largest {
                    json,
                    limit: limit.get(),
                },
                None => scan::Output::Full { json },
            };
            args.scan(output).map(|_| ())
        }
        None => scan::scan(Path::new("."), 50, DEFAULT_WORKTREE_AGE_DAYS, text, None).map(|_| ()),
    }
}
