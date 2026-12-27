//! Command-line arguments and dispatch. A bare `buildshed` previews; `clean`
//! previews, confirms, then applies.

use crate::{Result, compression::unpack, restore, scan};
use clap::{Args, CommandFactory, Parser, Subcommand};
use std::{
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    time::Duration,
};

/// Dispatch the requested action, defaulting to a preview.
pub(crate) fn run() -> Result<()> {
    let cli = Cli::parse();
    let Some(command) = cli.command else {
        cli.args.scan(None, cli.json)?;
        return Ok(());
    };
    match command {
        Action::Clean(clean) => clean.run(),
        Action::Unpack { files } => {
            let mut problems = Vec::new();
            for file in files {
                match unpack::unpack(&file) {
                    Ok((restored, complete)) => {
                        writeln!(std::io::stdout(), "UNPACKED  {restored:?}")?;
                        if !complete {
                            eprintln!(
                                "warning: it lacks permissions or attributes that its archive has"
                            );
                        }
                    }
                    Err(error) => problems.push(format!("{file:?}: {error}")),
                }
            }
            if problems.is_empty() {
                return Ok(());
            }
            Err(problems.join("\nerror: ").into())
        }
        Action::Restore { root, check, .. } if check => restore::Restore::read(&root)?
            .check(std::io::stdout())
            .map_err(|error| error.to_string().into()),
        Action::Restore { root, yes, .. } => restore(&root, yes),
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

/// Preview, confirm, then unpack what `clean` compressed beneath `root`.
fn restore(root: &Path, yes: bool) -> Result<()> {
    let restore = restore::Restore::read(root)?;
    let mut stdout = std::io::stdout();
    for path in &restore.archived {
        writeln!(stdout, "UNPACK    {path:?}")?;
    }
    let files = scan::plural(restore.archived.len(), "file", "files");
    let question = format!("Unpack {files} and remove the archives?");
    let result = if restore.archived.is_empty() || agreed(yes, &question)? {
        restore.apply(stdout)
    } else {
        restore.finish(stdout)
    };
    result.map_err(|error| error.to_string().into())
}

/// Ask `question` on the terminal unless `yes` already answers it.
fn agreed(yes: bool, question: &str) -> Result<bool> {
    let stdin = std::io::stdin();
    let is_terminal = stdin.is_terminal();
    let agreed = yes || confirm(question, stdin.lock(), std::io::stderr(), is_terminal)?;
    if !agreed {
        writeln!(std::io::stdout(), "Nothing changed.")?;
    }
    Ok(agreed)
}

/// Ask `question` and read one answer line. Only `y` or `yes` (any case) agrees.
///
/// # Errors
/// Refuses to ask when the input is not a terminal, so piped or scripted runs
/// must opt in with `--yes`.
fn confirm(
    question: &str,
    mut input: impl BufRead,
    mut output: impl Write,
    is_terminal: bool,
) -> Result<bool> {
    if !is_terminal {
        return Err("refusing to change files without confirmation; rerun with --yes".into());
    }
    write!(output, "{question} [y/N] ")?;
    output.flush()?;
    let mut answer = String::new();
    if input.read_line(&mut answer)? == 0 {
        writeln!(output)?; // End of input: finish the prompt line.
    }
    let answer = answer.trim();
    Ok(answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes"))
}

#[derive(Parser)]
#[command(
    version,
    about = "Prepare source trees for archival. Without a command, preview; nothing changes.",
    args_conflicts_with_subcommands = true,
    subcommand_precedence_over_arg = true,
    after_help = "Examples:\n  buildshed                    Preview this directory\n  buildshed ~/projects         Preview another directory\n  buildshed clean ~/projects   Confirm, then delete verified outputs and stale worktrees\n  buildshed clean ~/projects --compress\n                               Also compress large files that cannot be rebuilt\n  buildshed restore ~/projects Unpack them, then list what to rebuild"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
    #[command(flatten)]
    args: ScanArgs,
    /// Emit one JSON object per line, ending with a summary.
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum Action {
    /// Preview, confirm, then delete verified outputs and stale worktrees.
    Clean(Clean),
    /// Unpack `.zst` archives beside themselves; keeps them and never replaces a file.
    Unpack {
        /// The archives, such as `server.log.zst`.
        #[arg(required = true, value_name = "FILE")]
        files: Vec<PathBuf>,
    },
    /// Unpack what `clean` compressed in DIR, then list what is left to rebuild.
    Restore {
        /// The directory that `clean` was given, or one inside it.
        #[arg(default_value = ".", value_name = "DIR")]
        root: PathBuf,
        /// Skip the confirmation prompt.
        #[arg(short, long)]
        yes: bool,
        /// Only test the archives and saved lists of versions, changing nothing.
        ///
        /// Fails if one is damaged or missing.
        #[arg(long, conflicts_with = "yes")]
        check: bool,
    },
    /// Print a shell completion script.
    Completions { shell: clap_complete::Shell },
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
        if !agreed(self.yes, &plan.question())? {
            return Ok(());
        }
        // Unlike a preview's, this error must not pass for a reader that closed
        // the pipe: outputs may be left.
        plan.delete().map_err(|error| error.to_string().into())
    }
}

#[derive(Args)]
struct ScanArgs {
    /// Directory to scan.
    #[arg(default_value = ".", value_name = "DIR")]
    root: PathBuf,
    /// Keep anything modified within DUR (`12h`, `7d`, `2w`; `0` disables).
    #[arg(long, value_name = "DUR", default_value = "7d", value_parser = parse_duration)]
    older_than: Duration,
    /// Only delete outputs of these tools (comma-separated or repeated).
    #[arg(
        long,
        value_name = "TOOL",
        value_delimiter = ',',
        value_parser = clap::builder::PossibleValuesParser::new(crate::rules::tools()),
        hide_possible_values = true,
        long_help = format!(
            "Only delete outputs of these tools (comma-separated or repeated). Large files are \
             still listed and, with --compress, compressed.\n\nTools: {}",
            crate::rules::tools().join(", ")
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
    /// List files, protected outputs and unrecognized ignored directories of at least SIZE
    /// (default 50MiB); with --compress, compress files of at least SIZE (default 1MiB).
    #[arg(long, value_name = "SIZE", value_parser = parse_size)]
    large: Option<u64>,
    /// Let `clean` compress files with zstd at LEVEL 1–10 (default 3; write `--compress=7`),
    /// and pack loose Git objects.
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

    fn ask(answer: &str, is_terminal: bool) -> (std::result::Result<bool, String>, String) {
        let mut output = Vec::new();
        let result = confirm("Delete?", answer.as_bytes(), &mut output, is_terminal)
            .map_err(|error| error.to_string());
        (result, String::from_utf8(output).unwrap())
    }

    #[test]
    fn only_yes_proceeds() {
        for answer in ["y\n", "Y\n", "yes\n", "YES\r\n", "  yes  \n", "y"] {
            assert_eq!(ask(answer, true), (Ok(true), "Delete? [y/N] ".into()));
        }
        for answer in ["", "\n", "n\n", "no\n", "yess\n", "ye\n", "y y\n"] {
            assert_eq!(ask(answer, true).0, Ok(false), "{answer:?}");
        }
    }

    #[test]
    fn refuses_without_a_terminal() {
        assert_eq!(
            ask("y\n", false),
            (
                Err("refusing to change files without confirmation; rerun with --yes".into()),
                String::new()
            )
        );
    }
}
