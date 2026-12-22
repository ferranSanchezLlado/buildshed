//! Buildshed prepares a source tree for archival: it deletes rebuildable outputs
//! and stale Git worktrees, and can compress large files.
//!
//! Every run previews first. `buildshed clean` then confirms and checks each
//! candidate again immediately before changing it:
//!
//! ```text
//!  walk ─▶ recognize ──────▶ protect ───────▶ preview ──────▶ confirm ─▶ revalidate ──▶ apply
//!  scan    rules             protection       scan::report    cli        scan::clean    scan::removal
//!          vcs::worktrees    vcs, fs::tree                                              vcs::worktrees
//!                                                                                       compression
//! ```
//!
//! | Module                | Role                                                  |
//! |-----------------------|-------------------------------------------------------|
//! | [`cli`]               | Arguments and dispatch                                |
//! | [`scan`]              | Discovery, the [`scan::Plan`], reporting, and cleanup |
//! | [`scan::removal`]     | Eligibility of a recognized directory and its removal |
//! | [`rules`]             | Recognizers for tool outputs, grouped by ecosystem    |
//! | [`rules::file`](mod@rules::file)       | Recognizers for individual generated files            |
//! | [`protection`]        | Reasons to keep a path and the checks that find them  |
//! | [`vcs`]               | Git index and ignore queries                          |
//! | [`vcs::worktrees`]    | Stale linked Git checkouts                            |
//! | [`fs`]                | Link-safe filesystem primitives                       |
//! | [`fs::tree`]          | Tree sizing that stops at protected entries           |
//! | [`compression`]       | Optional zstd archiving of large files                |
//!
//! To support a new tool, register a recognizer in [`rules`] (or
//! [`rules::file`](mod@rules::file) for single files); review-only hints go in
//! [`rules::review`]. Discovery and revalidation pick it up unchanged.

mod cli;
mod compression;
mod fs;
mod protection;
mod rules;
mod scan;
mod vcs;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> std::process::ExitCode {
    #[cfg(unix)]
    fs::raise_open_file_limit();
    match cli::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        // A closed pipe (`buildshed | head`) is the reader's choice, not a failure.
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::BrokenPipe) =>
        {
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
