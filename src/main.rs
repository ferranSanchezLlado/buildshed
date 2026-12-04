//! Find rebuildable project outputs before archiving a source tree.
//!
//! # Extending purgo
//! Register directory recognizers in [`rules`] (simple signatures as
//! table entries, the rest as functions) and individual generated files in
//! [`rules::file`]. Use [`fs`] to read evidence files. [`scan`] builds a plan and checks
//! each candidate's route, filesystem boundaries, and protection status again
//! before removal. Review-only hints belong in [`rules::review`].
//!
mod cli;
mod compression;
mod fs;
mod protection;
mod removal;
mod rules;
mod scan;
mod tree;
mod vcs;
mod worktrees;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> std::process::ExitCode {
    match cli::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
