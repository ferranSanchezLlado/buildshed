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

use super::{Context, Match, any, directory, file, marker, owner, plain_relative, read_text};
use crate::protection::Protection;

const CONFIG_LIMIT: u64 = 128 * 1024;
const TAG: &str = "CACHEDIR.TAG=Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo";

/// With split outputs, only the intermediate directory is a cache. The
/// separate target directory can hold deliverables and stays in place.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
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
    // Solana's tools write a random one if there is none, and it is the address of the
    // program. `anchor clean` keeps it, too.
    let key = marker(ctx.output, "deploy/*-keypair.json");
    // What test-fuzz found, and the calls it recorded, with or without `target/` around it.
    let inputs = ["corpus/", "afl/output/", "output/*/default/crashes/"];
    Some(
        Match::build(hint)
            .protected_if(any(ctx.output, &inputs), Protection::LocalData)
            .protected_if(key, Protection::SecretKey),
    )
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
    use crate::{protection::Protection, rules::recognize};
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

        // The address of a Solana program, which no build brings back.
        fs::create_dir_all(debug.join("deps")).unwrap();
        fs::create_dir(target.join("deploy")).unwrap();
        fs::write(target.join("deploy/demo.so"), "").unwrap();
        let kept = || context().unwrap().unwrap().rule.protection;
        assert_eq!(kept(), None);
        fs::write(target.join("deploy/demo-keypair.json"), "[1]").unwrap();
        assert_eq!(kept(), Some(Protection::SecretKey));
        fs::remove_dir_all(target.join("deploy")).unwrap();
        for (path, reason) in [
            ("corpus/demo::parse", Some(Protection::LocalData)),
            (
                "afl/output/demo::parse/default/crashes",
                Some(Protection::LocalData),
            ),
        ] {
            // Windows allows no `:` in a name.
            if cfg!(windows) {
                continue;
            }
            let path = target.join(path);
            fs::create_dir_all(&path).unwrap();
            assert_eq!(kept(), reason, "{path:?}");
            fs::remove_dir_all(path).unwrap();
        }

        // A complete profile is still not evidence without the manifest.
        assert!(context().unwrap().is_some());
        fs::remove_file(root.path().join("Cargo.toml")).unwrap();
        assert!(context().unwrap().is_none());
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
