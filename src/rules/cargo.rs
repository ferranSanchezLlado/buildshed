//! Cargo's combined target directories or a separately configured build cache.
//!
//! [`has_output_markers`] claims a candidate before any project lookup, so a
//! Cargo-shaped directory never falls through to another tool's rule.
//!
//! Like every rule, this one reads settings from the tree only: the same tree
//! must not look different because of a shell's `CARGO_TARGET_DIR`.
use crate::fs::{EntryKind, EntryMetadata};
use serde::Deserialize;
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use super::{Context, Match, all, directory, file, marker, owner, plain_relative, read_text};

const CONFIG_LIMIT: u64 = 128 * 1024;
const TAG: &str = "CACHEDIR.TAG=Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo";

/// What no build brings back, in a target directory or in that of one platform in it.
const KEPT: &[&str] = &[
    // Solana's tools write a random key if there is none, and it is the address of the
    // program. `anchor clean` keeps it, too.
    "deploy/*-keypair.json",
    // What test-fuzz found, and the calls it recorded, with or without `target/` around it.
    "corpus/",
    "afl/output/",
    "output/*/default/crashes/",
    // The history of Criterion's benchmarks.
    "criterion/",
    // Packages that may have been shipped: of cargo-deb, cargo-generate-rpm, cargo-wix,
    // cargo-dist and maturin.
    "debian/*.deb",
    "*/debian/*.deb",
    "generate-rpm/*.rpm",
    "*/generate-rpm/*.rpm",
    "wix/*.msi",
    "distrib/",
    "wheels/*.whl",
    // Packagers that run after the build often write beside the program.
    "release/*.dmg",
    "release/*.msi",
    "release/*.deb",
    "release/*.AppImage",
];

/// Whether `output` holds some of [`KEPT`], maybe compressed by `clean`, or [`bundles`].
fn holds_kept(output: &Path) -> bool {
    KEPT.iter()
        .any(|name| marker(output, name) || marker(output, &format!("{name}.zst")))
        || bundles(output, 1)
}

/// Whether a profile in `dir`, or up to `depth` levels further down, holds packages of
/// Tauri or cargo-bundle. Those of `debug` are not for shipping, and `doc/bundle/` is the
/// documentation of a crate.
fn bundles(dir: &Path, depth: u8) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let (path, name) = (entry.path(), entry.file_name());
            entry.file_type().is_ok_and(|kind| kind.is_dir())
                && name != "debug"
                && name != "doc"
                && (directory(&path, "bundle") || depth > 0 && bundles(&path, depth - 1))
        })
    })
}

/// Matches a target directory, unless it [`holds_kept`].
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let hint = target_dir(ctx)?;
    (!holds_kept(ctx.output)).then(|| Match::build(hint))
}

/// Matches what can go of a target directory that [`holds_kept`]: the debug
/// builds, and what Cargo needs to link the others, but not what it linked.
pub(super) fn intermediates(ctx: &Context<'_>) -> Option<Match> {
    let (profile, output) = match ctx.name {
        "debug" => (ctx.output, ctx.parent),
        "deps" | "build" | "incremental" => (ctx.parent, ctx.parent.parent()?),
        _ => return None,
    };
    // `clean` checks again after each deletion, so these must not be among what goes.
    if !all(profile, &[".cargo-lock", ".fingerprint/"]) {
        return None;
    }
    let target = Context {
        parent: output.parent()?,
        output,
        name: output.file_name()?.to_str()?,
        scope: ctx.scope,
    };
    (output.starts_with(ctx.scope) && holds_kept(output))
        .then(|| target_dir(&target))
        .flatten()
        .map(Match::build)
}

/// How to fill `ctx.output` again if it is a target directory. With split outputs, only
/// the intermediate directory is a cache. The separate target directory can hold
/// deliverables and stays in place.
fn target_dir(ctx: &Context<'_>) -> Option<&'static str> {
    let project = owner(ctx.parent, ctx.scope, &["Cargo.toml"])?;
    let build = config(project)?.build;
    let target = output_dir(project, build.target_dir.as_deref().unwrap_or("target"))?;
    let mut hint = "cargo build [--release]";
    if let Some(build_dir) = build.build_dir {
        // A stray .rustc_info.json alone is not evidence of a split cache.
        // Cargo 1.100 no longer writes `deps/` or `.fingerprint/` here.
        if !file(ctx.output, ".rustc_info.json")
            || !has_profile(ctx.output, ".cargo-build-lock", ["build", "incremental"])
        {
            return None;
        }
        // Finished binaries nested inside the cache must stay.
        let target = target.canonicalize().unwrap_or(target);
        if target != ctx.output && target.starts_with(ctx.output) {
            return None;
        }
        if output_dir(project, &build_dir)? != ctx.output {
            return None;
        }
    } else if target != ctx.output || target != project.join("target") {
        // Cargo tags a target directory only when it creates it, so an untagged
        // one was the project's own, such as `target-dir = "web"`.
        if !marker(ctx.output, TAG) {
            return None;
        }
        // `cargo llvm-cov` and `cargo fuzz` give Cargo a directory within it, and an
        // editor, a script or a shell's `CARGO_TARGET_DIR` one of any name.
        if target != ctx.output && ctx.output.starts_with(&target) {
            hint =
                "rerun the Cargo tool that made it, such as cargo llvm-cov or cargo fuzz coverage";
        } else if target != ctx.output {
            hint = "cargo build, with the options that chose this directory";
        }
    }
    Some(hint)
}

/// Detects Cargo's own bookkeeping: rustc metadata or one complete profile.
pub(super) fn has_output_markers(output: &Path) -> bool {
    file(output, ".rustc_info.json") || has_profile(output, ".cargo-lock", [".fingerprint", "deps"])
}

fn has_profile(output: &Path, lock: &str, dirs: [&str; 2]) -> bool {
    ["debug", "release"].iter().any(|p| {
        let profile = output.join(p);
        directory(output, p)
            && dirs.iter().all(|dir| directory(&profile, dir))
            && file(&profile, lock)
    })
}

/// Resolves a literal, project-relative setting; Cargo's templates are unknown.
fn output_dir(project: &Path, configured: &str) -> Option<PathBuf> {
    let path = Path::new(configured);
    let path = path.strip_prefix(".").unwrap_or(path);
    (!configured.contains(['{', '}']) && plain_relative(path)).then(|| project.join(path))
}

#[derive(Default, Deserialize)]
struct Config {
    #[serde(default)]
    build: Build,
    include: Option<serde::de::IgnoredAny>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Build {
    target_dir: Option<String>,
    build_dir: Option<String>,
}

/// Cargo prefers the extensionless file. Only a genuinely absent config
/// permits falling back; linked, unreadable and indirect settings are unknown.
fn config(project: &Path) -> Option<Config> {
    let dir = project.join(".cargo");
    let parent = EntryMetadata::read(project).ok()?;
    let metadata = match EntryMetadata::read_child(&dir, &parent, EntryKind::is_dir) {
        Ok(Some(metadata)) => metadata,
        Err(e) if e.kind() == ErrorKind::NotFound => return Some(Config::default()),
        _ => return None,
    };
    for name in ["config", "config.toml"] {
        let path = dir.join(name);
        match EntryMetadata::read_child(&path, &metadata, EntryKind::is_file) {
            Ok(Some(_)) => (),
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            _ => return None,
        }
        let config: Config = toml::from_str(&read_text(&path, CONFIG_LIMIT)?).ok()?;
        return config.include.is_none().then_some(config);
    }
    Some(Config::default())
}

#[cfg(test)]
mod tests {
    use crate::rules::{recognize, tests::write};
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn profile_fallback_requires_all_markers_in_the_same_profile() {
        let root = tempdir().unwrap();
        let target = root.path().join("target");
        fs::write(root.path().join("Cargo.toml"), "").unwrap();
        let debug = target.join("debug");
        fs::create_dir_all(debug.join(".fingerprint")).unwrap();
        fs::create_dir_all(debug.join("deps")).unwrap();
        fs::write(debug.join(".cargo-lock"), "").unwrap();
        let context = || recognize(&target, root.path());
        assert!(context().unwrap().is_some());

        fs::remove_file(debug.join(".cargo-lock")).unwrap();
        fs::create_dir_all(target.join("release")).unwrap();
        fs::write(target.join("release/.cargo-lock"), "").unwrap();
        fs::create_dir_all(target.join("release/deps")).unwrap();
        assert!(context().unwrap().is_none());

        fs::write(debug.join(".cargo-lock"), "").unwrap();
        fs::remove_dir_all(debug.join("deps")).unwrap();
        assert!(context().unwrap().is_none());

        fs::create_dir_all(debug.join("deps")).unwrap();
        // A complete profile is still not evidence without the manifest.
        assert!(context().unwrap().is_some());
        fs::remove_file(root.path().join("Cargo.toml")).unwrap();
        assert!(context().unwrap().is_none());
    }

    #[test]
    fn only_intermediates_go_beside_what_no_build_brings_back() {
        let root = tempdir().unwrap();
        let target = root.path().join("target");
        let found = |path: &str| {
            let found = recognize(&target.join(path), root.path()).unwrap();
            found.is_some()
        };
        write(&root.path().join("Cargo.toml"), "");
        write(&target.join(".rustc_info.json"), "{}");
        for profile in ["debug", "release"] {
            write(&target.join(profile).join(".cargo-lock"), "");
            for dir in [".fingerprint", "deps", "build", "bundle"] {
                fs::create_dir_all(target.join(profile).join(dir)).unwrap();
            }
        }
        let parts = ["debug", "release/deps", "release/build"];
        for kept in [
            "release/bundle/dmg/app.dmg",
            "x86_64-pc-windows-msvc/release/bundle/msi/app.msi",
            "dist/bundle/dmg/app.dmg",
            "x86_64-pc-windows-msvc/dist/bundle/nsis/app.exe",
            "debian/app.deb",
            "release/app.dmg",
            "wheels/app.whl",
            "wheels/compressed.whl.zst",
            "deploy/demo-keypair.json",
            "corpus/parse/1",
            "criterion/parse/base/estimates.json",
            "afl/output/parse/default/crashes/1",
        ] {
            fs::remove_dir_all(target.join("release/bundle")).unwrap_or_default();
            assert!(found("") && !parts.iter().any(|part| found(part)), "{kept}");
            write(&target.join(kept), "");
            assert!(!found("") && parts.iter().all(|part| found(part)), "{kept}");
            assert!(!found("release") && !found("release/bundle"), "{kept}");
            // As between two deletions of a `clean`.
            fs::rename(target.join("release/deps"), target.join("moved")).unwrap();
            assert!(found("release/build"));
            fs::rename(target.join("moved"), target.join("release/deps")).unwrap();
            fs::remove_file(target.join(kept)).unwrap();
            let mut dir = target.join(kept);
            while dir.pop() && dir != target && !dir.ends_with("release") {
                fs::remove_dir(&dir).unwrap_or_default();
            }
        }
        write(&target.join("deploy/demo-keypair.json"), "");
        write(
            &root.path().join(".cargo/config.toml"),
            "[build]\nbuild-dir='cache'\n",
        );
        assert!(!found("debug") && !found("release/deps"));
    }

    #[cfg(unix)]
    #[test]
    fn config_and_cargo_directory_symlinks_are_rejected() {
        use std::os::unix::fs::symlink;
        let root = tempdir().unwrap();
        let project = root.path();
        fs::write(project.join("Cargo.toml"), "").unwrap();
        let outside = tempdir().unwrap();
        fs::create_dir(project.join(".cargo")).unwrap();
        fs::write(
            outside.path().join("config.toml"),
            "[build]\ntarget-dir='artifacts'\n",
        )
        .unwrap();
        symlink(
            outside.path().join("config.toml"),
            project.join(".cargo/config.toml"),
        )
        .unwrap();
        let output = project.join("artifacts");
        fs::create_dir(&output).unwrap();
        fs::write(output.join(".rustc_info.json"), "{}").unwrap();
        assert!(recognize(&output, project).unwrap().is_none());

        let project2 = tempdir().unwrap();
        let outside2 = tempdir().unwrap();
        fs::write(project2.path().join("Cargo.toml"), "").unwrap();
        fs::write(
            outside2.path().join("config.toml"),
            "[build]\ntarget-dir='artifacts'\n",
        )
        .unwrap();
        symlink(outside2.path(), project2.path().join(".cargo")).unwrap();
        let output2 = project2.path().join("artifacts");
        fs::create_dir(&output2).unwrap();
        fs::write(output2.join(".rustc_info.json"), "{}").unwrap();
        assert!(recognize(&output2, project2.path()).unwrap().is_none());
        let default = project2.path().join("target");
        fs::create_dir(&default).unwrap();
        fs::write(default.join(".rustc_info.json"), "{}").unwrap();
        assert!(recognize(&default, project2.path()).unwrap().is_none());
    }
}
