//! Black-box tests of the buildshed CLI, grouped by topic. Ecosystem-specific
//! evidence lives in the `ecosystems` test binary.

#[path = "../common/mod.rs"]
mod common;

mod args;
mod clean;
mod compression;
mod git;
mod json;
mod output_dirs;
mod packing;
mod preview;
mod protection;
mod restore;
mod robustness;
mod saved;
mod selection;
mod staleness;
mod worktrees;
