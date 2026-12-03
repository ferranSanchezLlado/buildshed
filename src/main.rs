//! Find rebuildable project outputs before archiving a source tree.
//!
//! # Examples
//! ```sh
//! purgo                              # Preview the current directory
//! purgo ~/projects                    # Preview another directory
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
//! Register directory recognizers and their project manifests in [`rules`].
//! Use [`file_io`] to read evidence files; [`boundary`] and [`tree`] check
//! the route to a candidate. [`scan`] builds a plan, and cleanup revalidates
//! its entries before changing the filesystem. Review-only hints belong in
//! [`rules::review`].
//!
mod boundary;
mod compression;
mod file_io;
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
use std::{num::NonZeroUsize, path::PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const DEFAULT_WORKTREE_AGE_DAYS: u64 = 7;
const DEFAULT_LARGE_MIB: u64 = 50;

#[derive(Parser)]
#[command(
    version,
    about = "Preview rebuildable files. Run `purgo clean` to delete them.",
    args_conflicts_with_subcommands = true,
    subcommand_precedence_over_arg = true,
    after_help = "Examples:\n  purgo                    Preview this directory\n  purgo ~/projects         Preview another directory\n  purgo clean ~/projects   Delete verified outputs and stale worktrees"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
    #[command(flatten)]
    preview: Preview,
}

#[derive(Subcommand)]
enum Action {
    /// Preview generated files, caches, and stale registered Git worktrees.
    Scan(Preview),
    /// Delete verified outputs and stale worktrees; report what was removed.
    Clean {
        #[command(flatten)]
        args: ScanArgs,
        /// Delete only this exact path from the preview (repeatable).
        #[arg(long, value_name = "PATH", conflicts_with = "compress_large")]
        candidate: Vec<PathBuf>,
        /// Also print the full preview, including protected and review-only paths.
        #[arg(short, long, conflicts_with = "candidate")]
        verbose: bool,
    },
    /// Decode a `.zst` archive beside itself without replacing an existing path (Linux/macOS/Windows).
    Unpack { file: PathBuf },
}

#[derive(Args)]
struct Preview {
    #[command(flatten)]
    args: ScanArgs,
    /// Emit one JSON object per line, ending with a summary.
    #[arg(long)]
    json: bool,
    /// Show only the N largest verified removal candidates.
    #[arg(long, value_name = "N", conflicts_with = "compress_large")]
    largest: Option<NonZeroUsize>,
}

#[derive(Args)]
struct ScanArgs {
    #[arg(default_value = ".", value_name = "DIR")]
    root: PathBuf,
    /// Report large files at or above this size (default: 50 MiB).
    #[arg(long, value_name = "MIB")]
    large_mib: Option<u64>,
    /// Keep worktrees newer than this, including registered external checkouts.
    #[arg(long, value_name = "DAYS", default_value_t = DEFAULT_WORKTREE_AGE_DAYS)]
    older_than_days: u64,
    /// Include large-file archiving (preview only unless cleaning; level 1–10, default 3).
    #[arg(long, value_name = "LEVEL", num_args = 0..=1, require_equals = true, default_missing_value = "3", value_parser = clap::value_parser!(u8).range(0..=10))]
    compress_large: Option<u8>,
}

impl ScanArgs {
    fn scan(&self, output: scan::Output<'_>) -> Result<scan::Plan> {
        scan::scan(
            &self.root,
            self.large_mib.unwrap_or(DEFAULT_LARGE_MIB),
            self.older_than_days,
            output,
            self.compress_large,
        )
    }
}

/// Dispatch the requested action, defaulting to a preview of the current directory.
fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command.unwrap_or(Action::Scan(cli.preview)) {
        Action::Clean {
            args,
            candidate,
            verbose,
        } => {
            let output = if !candidate.is_empty() {
                scan::Output::Selected(&candidate)
            } else if verbose
                || args.large_mib.is_some()
                || args.compress_large.is_some_and(|level| level > 0)
            {
                scan::Output::Full { json: false }
            } else {
                scan::Output::Clean
            };
            args.scan(output)?.delete()
        }
        Action::Unpack { file } => unpack::unpack(&file),
        Action::Scan(Preview {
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
    }
}
