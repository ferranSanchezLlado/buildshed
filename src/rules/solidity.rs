//! What Hardhat and Foundry compiled from Solidity, never a record of a deployment or of a
//! failed test.
use super::{Context, Match, any, begins_with, file, file::read_prefix, marker, read_text};
use crate::{fs::holds_only, protection::Protection};
use rayon::prelude::*;
use std::{fs, io, path::Path};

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

/// Matches the `out` directory of Foundry: each file in it starts like those of `forge`.
pub(super) fn foundry_out(ctx: &Context<'_>) -> Option<Match> {
    // A contract in Yul has no ABI.
    let starts = [r#"{"abi":["#, r#"{"abi":null,"#, r#"{"id":""#];
    let written = |path: &Path| {
        starts
            .iter()
            .any(|start| begins_with(path, start.as_bytes()))
    };
    foundry(ctx, "out", "out").then(|| compiled("forge build", all_files(ctx.output, &written)))
}

/// Matches Foundry's cache with nothing but the index of `out`. The inputs that made tests
/// fail and the private part of a deployment's record may be there too.
pub(super) fn foundry_cache(ctx: &Context<'_>) -> Option<Match> {
    let index = "solidity-files-cache.json={\"_format\":\"\",\"paths\":{\"artifacts\":";
    let known = |name: &str| matches!(name, "solidity-files-cache.json" | "lint-cache.json");
    (foundry(ctx, "cache_path", "cache") && marker(ctx.output, index))
        .then(|| compiled("forge build", holds_only(ctx.output, known)))
}

fn compiled(hint: &'static str, all: bool) -> Match {
    Match::build(hint).protected_if(!all, Protection::UnexpectedEntry)
}

/// Whether the default profile in the `foundry.toml` beside it names the output as `key`.
fn foundry(ctx: &Context<'_>, key: &str, default: &str) -> bool {
    file(ctx.parent, "foundry.toml")
        && read_text(&ctx.parent.join("foundry.toml"), 1024 * 1024)
            .and_then(|text| text.parse::<toml::Table>().ok())
            .is_some_and(|config| {
                let profile = config.get("profile").and_then(|all| all.get("default"));
                let path = profile.and_then(|profile| profile.get(key)?.as_str());
                path.unwrap_or(default).trim_start_matches("./") == ctx.name
            })
}

/// Whether `written` holds for every file below `dir`, and nothing else is there.
fn all_files(dir: &Path, written: &(dyn Fn(&Path) -> bool + Sync)) -> bool {
    let entries = fs::read_dir(dir).and_then(Iterator::collect::<io::Result<Vec<_>>>);
    entries.is_ok_and(|entries| {
        entries.par_iter().all(|entry| {
            let path = entry.path();
            entry.file_type().is_ok_and(|kind| {
                kind.is_dir() && all_files(&path, written) || kind.is_file() && written(&path)
            })
        })
    })
}
