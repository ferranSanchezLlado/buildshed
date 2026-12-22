//! Cargo's combined target directory or a separately configured build cache.
//!
//! [`has_output_markers`] claims a candidate before any project lookup, so a
//! Cargo-shaped directory never falls through to another tool's rule.
use crate::fs::{EntryKind, EntryMetadata, read_regular};
use serde::Deserialize;
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use super::{Context, Match, directory, file, owner, plain_relative, python::has_valid_tag};

const CONFIG_LIMIT: u64 = 128 * 1024;

/// With split outputs, only the intermediate directory is a cache. The
/// separate target directory can hold deliverables and stays in place.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let project = owner(ctx.parent, ctx.scope, &["Cargo.toml"])?;
    let build = config(project)?.build;
    // Keep developer settings out of unit fixtures; CLI tests cover overrides.
    let env = |name| {
        if cfg!(test) {
            None
        } else {
            std::env::var_os(name)
        }
    };
    let target = output_dir(
        project,
        env("CARGO_TARGET_DIR").or_else(|| env("CARGO_BUILD_TARGET_DIR")),
        build.target_dir,
    )?;
    let cache = env("CARGO_BUILD_BUILD_DIR");
    let expected = if cache.is_some() || build.build_dir.is_some() {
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
        output_dir(project, cache, build.build_dir)?
    } else {
        // Cargo tags a target directory only when it creates it, so an untagged
        // one was the project's own, such as `target-dir = "web"`.
        if target != project.join("target") && !has_valid_tag(ctx.output).unwrap_or(false) {
            return None;
        }
        target
    };
    (expected == ctx.output).then(|| Match::build("cargo build [--release]"))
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

/// Config literals are project-relative, while relative environment overrides
/// are meaningful only when invoked from inside the project.
fn output_dir(
    project: &Path,
    env: Option<std::ffi::OsString>,
    configured: Option<String>,
) -> Option<PathBuf> {
    let path = env
        .as_deref()
        .map(Path::new)
        .unwrap_or_else(|| Path::new(configured.as_deref().unwrap_or("target")));
    if path.to_string_lossy().contains(['{', '}']) {
        return None;
    }
    let path = path.strip_prefix(".").unwrap_or(path);
    if env.is_some() {
        if path.is_absolute() {
            return path.canonicalize().ok();
        }
        let cwd = std::env::current_dir()
            .and_then(|cwd| cwd.canonicalize())
            .ok()?;
        if !cwd.starts_with(project) || !plain_relative(path) {
            return None;
        }
        return Some(cwd.join(path));
    }
    plain_relative(path).then(|| project.join(path))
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
        let bytes = read_regular(&path, CONFIG_LIMIT)?;
        let config: Config = toml::from_str(std::str::from_utf8(&bytes).ok()?).ok()?;
        return config.include.is_none().then_some(config);
    }
    Some(Config::default())
}

#[cfg(test)]
mod tests {
    use crate::rules::recognize;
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

        // A complete profile is still not evidence without the manifest.
        fs::create_dir_all(debug.join("deps")).unwrap();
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
