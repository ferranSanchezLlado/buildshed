//! Cargo target directories, at the default or a configured location.
//!
//! [`has_output_markers`] claims a candidate before any project lookup, so a
//! Cargo-shaped directory never falls through to another tool's rule.
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

use super::{Context, Match, directory, file, owner, plain_relative};

const CONFIG_LIMIT: u64 = 128 * 1024;

/// Matches the one target directory Cargo would use for the owning project.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    if !ctx.output.starts_with(ctx.scope) {
        return None;
    }
    let project = owner(ctx.parent, ctx.scope, &["Cargo.toml"])?;
    let expected = target_dir(project)?;
    (expected.starts_with(project) && expected == ctx.output)
        .then(|| Match::build("cargo build [--release]"))
}

/// Detects Cargo's own bookkeeping: rustc metadata or one complete profile.
pub(super) fn has_output_markers(output: &Path) -> bool {
    file(output, ".rustc_info.json")
        || ["debug", "release"].iter().any(|p| {
            let profile = output.join(p);
            directory(output, p)
                && directory(&profile, ".fingerprint")
                && directory(&profile, "deps")
                && file(&profile, ".cargo-lock")
        })
}

/// Where Cargo writes `project`'s output, or `None` when that is unknowable.
///
/// A configured location is canonicalized; the default is the literal
/// `project/target`, as the scanner reached it without following links.
fn target_dir(project: &Path) -> Option<PathBuf> {
    if let Some(raw) = target_dir_env() {
        let path = PathBuf::from(raw);
        if path.is_absolute() {
            return path.canonicalize().ok();
        }
        // A relative override resolves against Cargo's working directory,
        // which is only meaningful inside this project.
        let cwd = std::env::current_dir()
            .and_then(|cwd| cwd.canonicalize())
            .ok()?;
        if !cwd.starts_with(project) {
            return None;
        }
        return cwd.join(path).canonicalize().ok();
    }
    match config_target_dir(project) {
        Some(Config::Value(path)) if plain_relative(Path::new(&path)) => {
            project.join(path).canonicalize().ok()
        }
        Some(Config::Value(_) | Config::Invalid) => None,
        Some(Config::Missing) => Some(project.join("target")),
        // An unreadable or linked config may still set a target directory.
        None => (!config_present_or_ambiguous(project)).then(|| project.join("target")),
    }
}

/// `CARGO_TARGET_DIR`, ignored by unit tests so a developer's setting cannot
/// change their outcome. Integration tests cover the override.
///
/// Reading it once in `main` would remove this test-only branch, but that
/// needs plumbing through the scanner and removal modules.
fn target_dir_env() -> Option<OsString> {
    if cfg!(test) {
        None
    } else {
        std::env::var_os("CARGO_TARGET_DIR")
    }
}

/// `build.target-dir` in `.cargo/config.toml`.
enum Config {
    Missing,
    Invalid,
    Value(String),
}

/// Reads `build.target-dir`; `None` means the config is absent or unusable.
fn config_target_dir(project: &Path) -> Option<Config> {
    let dir = project.join(".cargo");
    if !fs::symlink_metadata(&dir).ok()?.file_type().is_dir() {
        return None;
    }
    let bytes = crate::fs::read_regular(&dir.join("config.toml"), CONFIG_LIMIT)?;
    let value: toml::Value = toml::from_str(std::str::from_utf8(&bytes).ok()?).ok()?;
    let Some(target_dir) = value.get("build").and_then(|build| build.get("target-dir")) else {
        return Some(Config::Missing);
    };
    Some(match target_dir.as_str() {
        Some(path) => Config::Value(path.to_owned()),
        None => Config::Invalid,
    })
}

/// Reports whether `.cargo/config.toml` may exist even though it was unreadable.
fn config_present_or_ambiguous(project: &Path) -> bool {
    let not_found = |result: io::Result<fs::Metadata>| matches!(result, Err(error) if error.kind() == io::ErrorKind::NotFound);
    let dir = project.join(".cargo");
    match fs::symlink_metadata(&dir) {
        Ok(metadata) if metadata.file_type().is_dir() => {
            !not_found(fs::symlink_metadata(dir.join("config.toml")))
        }
        result => !not_found(result),
    }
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
