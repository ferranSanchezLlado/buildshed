//! What Hardhat compiled from Solidity, never a record of a deployment.
use super::{Context, Match, any, file::read_prefix};
use crate::protection::Protection;
use std::{fs, path::Path};

const HARDHAT: &[&str] = &[
    "hardhat.config.ts",
    "hardhat.config.js",
    "hardhat.config.mjs",
    "hardhat.config.cjs",
    "hardhat.config.mts",
    "hardhat.config.cts",
];

/// Matches Hardhat's `artifacts`: each file in it says that Hardhat 2 or 3 wrote it.
pub(super) fn hardhat_artifacts(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == "artifacts" && any(ctx.parent, HARDHAT))
        .then(|| compiled("hardhat compile", all_files(ctx.output, &hardhat_file)))
}

/// Matches Hardhat's `cache` with the index of `artifacts`, and in version 3 its compiled
/// tests. The history of its console may be there too.
pub(super) fn hardhat_cache(ctx: &Context<'_>) -> Option<Match> {
    let index = "solidity-files-cache.json={\n  \"_format\": \"hh-sol-cache-";
    let written = |path: &Path| path.ends_with("compile-cache.json") || hardhat_file(path);
    (ctx.name == "cache"
        && any(ctx.parent, HARDHAT)
        && any(ctx.output, &[index, "compile-cache.json"]))
    .then(|| compiled("hardhat compile", all_files(ctx.output, &written)))
}

fn hardhat_file(path: &Path) -> bool {
    path.ends_with("artifacts.d.ts")
        || read_prefix(path, 128).is_some_and(|start| {
            let start = String::from_utf8_lossy(&start).replace(' ', "");
            start.contains(r#""_format":"hh-"#) || start.contains(r#""_format":"hh3-"#)
        })
}

fn compiled(hint: &'static str, all: bool) -> Match {
    Match::build(hint).protected_if(!all, Protection::UnexpectedEntry)
}

/// Whether `written` holds for every file below `dir`, and nothing else is there.
fn all_files(dir: &Path, written: &dyn Fn(&Path) -> bool) -> bool {
    fs::read_dir(dir).is_ok_and(|mut entries| {
        entries.all(|entry| {
            entry.is_ok_and(|entry| {
                let path = entry.path();
                entry.file_type().is_ok_and(|kind| {
                    kind.is_dir() && all_files(&path, written) || kind.is_file() && written(&path)
                })
            })
        })
    })
}
