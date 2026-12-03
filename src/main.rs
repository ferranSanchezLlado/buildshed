//! Find rebuildable project outputs before archiving a source tree.
//!
//! # Extending purgo
//! Register directory recognizers and their project manifests in [`rules`].
//! Use [`file_io`] to read evidence files. [`scan`] builds a plan and checks
//! each candidate's route, filesystem boundaries, and protection status again
//! before removal. Review-only hints belong in [`rules::review`].
//!
mod boundary;
mod cli;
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

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    cli::run()
}
