//! Command-line arguments and dispatch. A bare `buildshed` previews; `clean`
//! previews, confirms, then applies.

use crate::{Result, compression::unpack, scan};
use clap::{Args, CommandFactory, Parser, Subcommand};
use std::{
    io::{IsTerminal, Write},
    path::PathBuf,
    time::Duration,
};

/// Dispatch the requested action, defaulting to a preview.
pub(crate) fn run() -> Result<()> {
    let cli = Cli::parse();
    match cli.command.unwrap_or(Action::Scan(cli.preview)) {
        Action::Scan(preview) => preview.run(),
        Action::Clean(clean) => clean.run(),
        Action::Unpack { file } => {
            let restored = unpack::unpack(&file).map_err(|error| format!("{file:?}: {error}"))?;
            writeln!(std::io::stdout(), "UNPACKED  {restored:?}")?;
            Ok(())
        }
        Action::Completions { shell } => {
            let mut command = Cli::command();
            let name = command.get_name().to_owned();
            let mut script = Vec::new();
            clap_complete::generate(shell, &mut command, name, &mut script);
            std::io::stdout().write_all(&script)?;
            Ok(())
        }
    }
}

#[derive(Parser)]
#[command(
    version,
    about = "Preview rebuildable files. Run `buildshed clean` to delete them.",
    args_conflicts_with_subcommands = true,
    subcommand_precedence_over_arg = true,
    after_help = "Examples:\n  buildshed                    Preview this directory\n  buildshed ~/projects         Preview another directory\n  buildshed clean ~/projects   Confirm, then delete verified outputs and stale worktrees"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
    #[command(flatten)]
    preview: Preview,
}

#[derive(Subcommand)]
enum Action {
    /// Preview generated files, caches, and stale registered Git worktrees (default).
    Scan(Preview),
    /// Preview, confirm, then delete verified outputs and stale worktrees.
    Clean(Clean),
    /// Restore a `.zst` archive beside itself; never replaces an existing file.
    Unpack { file: PathBuf },
    /// Print a shell completion script.
    Completions { shell: clap_complete::Shell },
}

#[derive(Args)]
struct Preview {
    #[command(flatten)]
    args: ScanArgs,
    /// Emit one JSON object per line, ending with a summary.
    #[arg(long)]
    json: bool,
}

impl Preview {
    fn run(&self) -> Result<()> {
        self.args.scan(None, self.json)?;
        Ok(())
    }
}

#[derive(Args)]
struct Clean {
    #[command(flatten)]
    args: ScanArgs,
    /// Skip the confirmation prompt.
    #[arg(short, long)]
    yes: bool,
    /// Emit one JSON object per line: the preview, each change, then a summary. Needs --yes.
    #[arg(long, requires = "yes")]
    json: bool,
    /// Delete only this path from the preview (repeatable).
    ///
    /// Give the path as the preview prints it: relative to DIR, or absolute
    /// beneath DIR. A leading `./` and repeated or trailing separators are
    /// ignored; `..` is rejected, never resolved. Letter case and Unicode
    /// normalization must match the preview exactly, even on filesystems that
    /// ignore them.
    #[arg(long, value_name = "PATH", conflicts_with_all = ["compress", "reclaim"])]
    candidate: Vec<PathBuf>,
}

impl Clean {
    fn run(&self) -> Result<()> {
        let selection = (!self.candidate.is_empty()).then_some(self.candidate.as_slice());
        let plan = self.args.scan(selection, self.json)?;
        if plan.is_empty() && !self.json {
            writeln!(std::io::stdout(), "Nothing to clean.")?;
            return Ok(());
        }
        if !self.yes {
            let stdin = std::io::stdin();
            let is_terminal = stdin.is_terminal();
            if !plan.confirm(stdin.lock(), std::io::stderr().lock(), is_terminal)? {
                writeln!(std::io::stdout(), "Nothing changed.")?;
                return Ok(());
            }
        }
        // Unlike a preview's, this error must not pass for a reader that closed
        // the pipe: outputs may be left.
        plan.delete().map_err(|error| error.to_string().into())
    }
}

#[derive(Args)]
struct ScanArgs {
    #[arg(default_value = ".", value_name = "DIR")]
    root: PathBuf,
    /// Only remove outputs and worktrees with no modification within DUR (`12h`, `7d`, `2w`; `0` disables).
    #[arg(long, value_name = "DUR", default_value = "7d", value_parser = parse_duration)]
    older_than: Duration,
    /// Restrict removal candidates to these tools (comma-separated or repeated).
    #[arg(
        long,
        value_name = "TOOL",
        value_delimiter = ',',
        value_parser = clap::builder::PossibleValuesParser::new(crate::rules::TOOLS),
        hide_possible_values = true,
        long_help = format!(
            "Restrict removal candidates to these tools (comma-separated or repeated).\n\nTools: {}",
            crate::rules::TOOLS.join(", ")
        )
    )]
    only: Vec<String>,
    /// Select the fewest outputs totaling at least SIZE (e.g. `5GiB`).
    ///
    /// Counts logical bytes, not free disk space. Fails before cleanup if
    /// there isn't enough. Skips file review and excludes worktrees unless
    /// explicitly selected with --only.
    #[arg(long, value_name = "SIZE", value_parser = parse_goal, conflicts_with_all = ["large", "compress"])]
    reclaim: Option<u64>,
    /// Report files at or above SIZE for review; also the compression threshold (e.g. `50MiB`).
    #[arg(long, value_name = "SIZE", default_value = "50MiB", value_parser = parse_size)]
    large: u64,
    /// Archive large files with zstd at LEVEL 1–10 (default 3; write `--compress=7`). Preview only in `scan`.
    #[arg(long, value_name = "LEVEL", num_args = 0..=1, require_equals = true, default_missing_value = "3", value_parser = clap::value_parser!(u8).range(1..=10))]
    compress: Option<u8>,
    /// List every small output and protected path.
    #[arg(short, long)]
    verbose: bool,
}

impl ScanArgs {
    fn scan(&self, selection: Option<&[PathBuf]>, json: bool) -> Result<scan::Plan> {
        let options = scan::Options {
            large: self.large,
            older_than: self.older_than,
            verbose: self.verbose,
            only: self.only.clone(),
            compress_level: self.compress,
            json,
        };
        let selection = match (selection, self.reclaim) {
            (Some(paths), _) => scan::Selection::Paths(paths),
            (_, Some(bytes)) => scan::Selection::Reclaim(bytes),
            _ => scan::Selection::All,
        };
        scan::scan(&self.root, &options, selection)
    }
}

fn parse_goal(text: &str) -> std::result::Result<u64, String> {
    match parse_size(text)? {
        0 => Err("expected a positive size (e.g. 5GiB)".into()),
        bytes => Ok(bytes),
    }
}

/// Parse `0` or an integer followed by `h`, `d`, or `w`.
fn parse_duration(text: &str) -> std::result::Result<Duration, String> {
    if text == "0" {
        return Ok(Duration::ZERO);
    }
    let error = || "expected 0 or a number followed by h, d, or w (e.g. 12h, 7d, 2w)".to_owned();
    let (number, hours) = [('h', 1), ('d', 24), ('w', 24 * 7)]
        .into_iter()
        .find_map(|(unit, hours)| Some((text.strip_suffix(unit)?, hours)))
        .ok_or_else(error)?;
    number
        .parse::<u64>()
        .ok()
        .filter(|_| number.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|count| count.checked_mul(hours * 3600))
        .map(Duration::from_secs)
        .ok_or_else(error)
}

/// Parse `0` or an integer followed by a case-insensitive byte unit.
fn parse_size(text: &str) -> std::result::Result<u64, String> {
    if text == "0" {
        return Ok(0);
    }
    let error = || {
        "expected 0 or a number followed by B, KiB, MiB, GiB, TiB, KB, MB, GB, or TB (e.g. 50MiB)"
            .to_owned()
    };
    let split = text.find(|c: char| !c.is_ascii_digit()).ok_or_else(error)?;
    let (number, unit) = text.split_at(split);
    let multiplier: u64 = match unit.to_ascii_lowercase().as_str() {
        "b" => 1,
        "kib" => 1 << 10,
        "mib" => 1 << 20,
        "gib" => 1 << 30,
        "tib" => 1 << 40,
        "kb" => 1_000,
        "mb" => 1_000_000,
        "gb" => 1_000_000_000,
        "tb" => 1_000_000_000_000,
        _ => return Err(error()),
    };
    number
        .parse::<u64>()
        .ok()
        .and_then(|count| count.checked_mul(multiplier))
        .ok_or_else(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        let hour = Duration::from_secs(3600);
        for (text, expected) in [
            ("0", Duration::ZERO),
            ("0h", Duration::ZERO),
            ("12h", hour * 12),
            ("7d", hour * 24 * 7),
            ("2w", hour * 24 * 14),
        ] {
            assert_eq!(parse_duration(text), Ok(expected), "{text}");
        }
        for text in [
            "",
            "7",
            "1",
            "d",
            "7D",
            "7days",
            "-1d",
            "+1d",
            " 7d",
            "1.5d",
            "7m",
            "7é",
            "é",
            "7s",
            "99999999999999999999w",
            "3000000000000000w",
        ] {
            assert!(parse_duration(text).is_err(), "accepted {text:?}");
        }
    }

    #[test]
    fn sizes() {
        for (text, expected) in [
            ("0", 0),
            ("0B", 0),
            ("512B", 512),
            ("1KiB", 1024),
            ("50MiB", 50 << 20),
            ("50mib", 50 << 20),
            ("2GIB", 2 << 30),
            ("1TiB", 1 << 40),
            ("1KB", 1000),
            ("3mb", 3_000_000),
            ("1Gb", 1_000_000_000),
            ("1TB", 1_000_000_000_000),
        ] {
            assert_eq!(parse_size(text), Ok(expected), "{text}");
        }
        for text in [
            "",
            "1",
            "50",
            "MiB",
            "1.5MiB",
            "-1MiB",
            "+1MiB",
            "1 MiB",
            "1PiB",
            "1é",
            "é",
            "1k",
            "1KiBs",
            "20000000TiB",
        ] {
            assert!(parse_size(text).is_err(), "accepted {text:?}");
        }
    }

    #[test]
    fn command_line_is_well_formed() {
        Cli::command().debug_assert();
    }
}
