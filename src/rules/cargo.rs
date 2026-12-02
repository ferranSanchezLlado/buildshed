//! Recognizes Cargo build outputs and review-only coverage files.
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::Read,
    path::{Component, Path, PathBuf},
};

use super::{directory, file};

const CONFIG_LIMIT: u64 = 128 * 1024;
enum TargetDirConfig {
    Missing,
    Invalid,
    Value(String),
}

/// One Cargo decision path for the default and configured output locations.
/// Output markers are checked before walking project ancestry or reading config.
pub(super) fn recognize_scoped(
    parent: &Path,
    output: &Path,
    scope: &Path,
) -> crate::Result<Option<super::Match>> {
    if !output.starts_with(scope) || !has_output_markers(output) {
        return Ok(None);
    }
    let mut at = parent;
    let mut project = None;
    loop {
        if at.starts_with(scope) && file(at, "Cargo.toml") {
            project = Some(at.to_owned());
            break;
        }
        if at == scope {
            break;
        }
        let Some(next) = at.parent() else { break };
        if !next.starts_with(scope) {
            break;
        }
        at = next;
    }
    let Some(project) = project else {
        return Ok(None);
    };

    let (has_custom, custom) = if let Some(raw) = std::env::var_os("CARGO_TARGET_DIR") {
        let path = PathBuf::from(raw);
        let expected = if path.is_absolute() {
            path
        } else {
            let Ok(cwd) = std::env::current_dir().and_then(|path| path.canonicalize()) else {
                return Ok(None);
            };
            if !cwd.starts_with(&project) {
                return Ok(None);
            }
            cwd.join(path)
        };
        (true, expected.canonicalize().ok())
    } else {
        let config = project.join(".cargo/config.toml");
        match bounded_config_value(&config) {
            Some(TargetDirConfig::Value(path)) => {
                let expected = safe_relative(Path::new(&path))
                    .then(|| {
                        config
                            .parent()
                            .and_then(Path::parent)
                            .unwrap_or(&project)
                            .join(path)
                            .canonicalize()
                            .ok()
                    })
                    .flatten();
                (true, expected)
            }
            Some(TargetDirConfig::Invalid) => (true, None),
            Some(TargetDirConfig::Missing) => (false, None),
            None => (config_is_present_or_ambiguous(&project), None),
        }
    };
    if has_custom {
        let Some(expected) = custom else {
            return Ok(None);
        };
        if !expected.starts_with(&project) || expected != output {
            return Ok(None);
        }
        return Ok(Some(super::Match::build("cargo build [--release]")));
    }
    Ok((output.file_name().is_some_and(|name| name == "target")
        && output == project.join("target"))
    .then(|| super::Match::build("cargo build [--release]")))
}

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

fn bounded_config_value(path: &Path) -> Option<TargetDirConfig> {
    let dir = path.parent()?;
    let dir_meta = fs::symlink_metadata(dir).ok()?;
    if !dir_meta.file_type().is_dir() {
        return None;
    }
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > CONFIG_LIMIT {
        return None;
    }
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(CONFIG_LIMIT + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > CONFIG_LIMIT {
        return None;
    }
    let value: toml::Value = toml::from_str(&text).ok()?;
    let Some(target_dir) = value.get("build").and_then(|build| build.get("target-dir")) else {
        return Some(TargetDirConfig::Missing);
    };
    Some(match target_dir.as_str() {
        Some(path) => TargetDirConfig::Value(path.to_owned()),
        None => TargetDirConfig::Invalid,
    })
}

fn config_is_present_or_ambiguous(project: &Path) -> bool {
    let dir = project.join(".cargo");
    match fs::symlink_metadata(&dir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => true,
        Ok(_) => {
            !matches!(fs::symlink_metadata(dir.join("config.toml")), Err(err) if err.kind() == std::io::ErrorKind::NotFound)
        }
    }
}

fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Cargo coverage artifacts are useful but not safe to remove automatically.
/// The caller should apply this only in a directory with a Cargo.toml.
pub(crate) fn review_file(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension == "profraw")
}

#[cfg(test)]
mod tests {
    use super::review_file;
    use std::{ffi::OsStr, fs};
    use tempfile::tempdir;

    #[test]
    fn profraw_is_review_only_and_not_name_only_cleanup_evidence() {
        assert!(review_file(OsStr::new("default_123.profraw")));
        assert!(!review_file(OsStr::new("default.profdata")));
        assert!(!review_file(OsStr::new("snapshot.profraw.backup")));
        assert!(!review_file(OsStr::new("Cargo.toml")));

        // The marker is recognized only alongside the project manifest.
        let root = tempdir().unwrap();
        let target = root.path().join("target");
        fs::create_dir_all(&target).unwrap();
        let profile = target.join("debug");
        fs::create_dir_all(profile.join(".fingerprint")).unwrap();
        fs::create_dir_all(profile.join("deps")).unwrap();
        fs::write(profile.join(".cargo-lock"), "").unwrap();
        assert!(
            super::recognize_scoped(root.path(), &target, root.path())
                .unwrap()
                .is_none()
        );
        fs::write(root.path().join("Cargo.toml"), "").unwrap();
        assert!(
            super::recognize_scoped(root.path(), &target, root.path())
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn profile_fallback_requires_all_markers_in_the_same_profile() {
        let root = tempdir().unwrap();
        let target = root.path().join("target");
        fs::write(root.path().join("Cargo.toml"), "").unwrap();
        let debug = target.join("debug");
        fs::create_dir_all(debug.join(".fingerprint")).unwrap();
        fs::create_dir_all(debug.join("deps")).unwrap();
        fs::write(debug.join(".cargo-lock"), "").unwrap();
        let context = || super::recognize_scoped(root.path(), &target, root.path());
        assert!(context().unwrap().is_some());

        fs::remove_file(debug.join(".cargo-lock")).unwrap();
        fs::create_dir_all(target.join("release")).unwrap();
        fs::write(target.join("release/.cargo-lock"), "").unwrap();
        fs::create_dir_all(target.join("release/deps")).unwrap();
        assert!(context().unwrap().is_none());

        fs::write(debug.join(".cargo-lock"), "").unwrap();
        fs::remove_dir_all(debug.join("deps")).unwrap();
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
        assert!(
            super::recognize_scoped(project, &output, project)
                .unwrap()
                .is_none()
        );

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
        assert!(
            super::recognize_scoped(project2.path(), &output2, project2.path())
                .unwrap()
                .is_none()
        );
        let default = project2.path().join("target");
        fs::create_dir(&default).unwrap();
        fs::write(default.join(".rustc_info.json"), "{}").unwrap();
        assert!(
            super::recognize_scoped(project2.path(), &default, project2.path())
                .unwrap()
                .is_none()
        );
    }
}
