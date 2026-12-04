//! Purgo prepares a source tree for archival: it deletes rebuildable outputs
//! and stale Git worktrees, and can compress large files.
//!
//! Every run previews first. `purgo clean` then confirms and checks each
//! candidate again immediately before changing it:
//!
//! ```text
//!  walk ──▶ recognize ──▶ protect ──▶ preview ──▶ confirm ──▶ revalidate ──▶ apply
//!  scan     rules         protection  scan::report cli        scan::clean    removal
//!           worktrees     vcs, tree                                          worktrees
//!                                                                            compression
//! ```
//!
//! | Module          | Role                                                       |
//! |-----------------|------------------------------------------------------------|
//! | [`cli`]         | Arguments and dispatch                                     |
//! | [`scan`]        | Discovery, the [`scan::Plan`], reporting, and cleanup      |
//! | [`rules`]       | Recognizers for tool outputs; [`rules::file`] for files    |
//! | [`removal`]     | Eligibility of a recognized directory and its removal      |
//! | [`protection`]  | Reasons to keep a path and the checks that find them       |
//! | [`worktrees`]   | Stale linked Git checkouts                                 |
//! | [`vcs`]         | Git index and ignore queries                               |
//! | [`tree`]        | Tree sizing that stops at protected entries                |
//! | [`fs`]          | Link-safe filesystem primitives                            |
//! | [`compression`] | Optional zstd archiving of large files                     |
//!
//! To support a new tool, register a recognizer in [`rules`] (or
//! [`rules::file`] for single files); review-only hints go in
//! [`rules::review`]. Discovery and revalidation pick it up unchanged.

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
