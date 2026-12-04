//! Command-line arguments and dispatch for previews, cleanup, and archive restoration.

use crate::{Result, compression::unpack, scan};
use clap::{Args, Parser, Subcommand};
use std::{num::NonZeroUsize, path::PathBuf};

/// Dispatch the requested action, defaulting to a preview.
pub(crate) fn run() -> Result<()> {
    let cli = Cli::parse();
    match cli.command.unwrap_or(Action::Scan(cli.preview)) {
        Action::Scan(preview) => preview.run(),
        Action::Clean(clean) => clean.run(),
        Action::Unpack { file } => unpack::unpack(&file),
    }
}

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
    Clean(Clean),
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
    /// Group verified removal candidates by first containing directory below the scan root.
    ///
    /// Direct children use `.`, and external worktrees use their absolute checkout paths.
    /// Directory buckets are totals, not paths to pass to `clean --candidate`.
    #[arg(long, conflicts_with_all = ["largest", "compress_large"])]
    by_directory: bool,
}

impl Preview {
    fn run(&self) -> Result<()> {
        let view = match self.largest {
            Some(limit) => scan::View::Largest(limit.get()),
            None if self.by_directory => scan::View::ByDirectory,
            None => scan::View::Full,
        };
        self.args.scan(view, self.json)?;
        Ok(())
    }
}

#[derive(Args)]
struct Clean {
    #[command(flatten)]
    args: ScanArgs,
    /// Delete only this exact path from the preview (repeatable).
    #[arg(long, value_name = "PATH", conflicts_with = "compress_large")]
    candidate: Vec<PathBuf>,
    /// Also print the full preview, including protected and review-only paths.
    #[arg(short, long, conflicts_with = "candidate")]
    verbose: bool,
}

impl Clean {
    fn run(&self) -> Result<()> {
        // An explicit size threshold requests large-file review; level zero disables compression.
        let view = if !self.candidate.is_empty() {
            scan::View::Selected(&self.candidate)
        } else if self.verbose
            || self.args.large_mib.is_some()
            || self.args.compress_large.is_some_and(|level| level > 0)
        {
            scan::View::Full
        } else {
            scan::View::Clean
        };
        self.args.scan(view, false)?.delete()
    }
}

const DEFAULT_WORKTREE_AGE_DAYS: u64 = 7;
const DEFAULT_LARGE_MIB: u64 = 50;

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
    fn scan(&self, view: scan::View<'_>, json: bool) -> Result<scan::Plan> {
        let options = scan::Options {
            large: self
                .large_mib
                .unwrap_or(DEFAULT_LARGE_MIB)
                .checked_mul(1024 * 1024)
                .ok_or("threshold is too large")?,
            older_than: std::time::Duration::from_secs(self.older_than_days.saturating_mul(86400)),
            verbose: false,
            only: Vec::new(),
            compress_level: self.compress_large,
            json,
        };
        scan::scan(&self.root, &options, view)
    }
}
