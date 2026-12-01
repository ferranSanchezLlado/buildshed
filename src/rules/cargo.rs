//! Recognizes Cargo build outputs and review-only coverage files.
use std::{ffi::OsStr, path::Path};

use super::{Context, directory, file};

/// Cargo project marker.
pub(super) const MANIFESTS: &[&str] = &["Cargo.toml"];

/// Matches a Cargo `target` directory using Cargo-specific markers.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    Ok((ctx.name == "target"
        && file(ctx.parent, "Cargo.toml")
        && (file(ctx.output, ".rustc_info.json")
            || ["debug", "release"].iter().any(|profile| {
                if !directory(ctx.output, profile) {
                    return false;
                }
                let profile = ctx.output.join(profile);
                directory(&profile, ".fingerprint")
                    && directory(&profile, "deps")
                    && file(&profile, ".cargo-lock")
            })))
    .then(|| super::Match::build("cargo build [--release]")))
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
            super::recognize(&super::Context {
                parent: root.path(),
                output: &target,
                name: "target",
            })
            .unwrap()
            .is_none()
        );
        fs::write(root.path().join("Cargo.toml"), "").unwrap();
        assert!(
            super::recognize(&super::Context {
                parent: root.path(),
                output: &target,
                name: "target",
            })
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
        let context = || super::Context {
            parent: root.path(),
            output: &target,
            name: "target",
        };
        assert!(super::recognize(&context()).unwrap().is_some());

        fs::remove_file(debug.join(".cargo-lock")).unwrap();
        fs::create_dir_all(target.join("release")).unwrap();
        fs::write(target.join("release/.cargo-lock"), "").unwrap();
        fs::create_dir_all(target.join("release/deps")).unwrap();
        assert!(super::recognize(&context()).unwrap().is_none());

        fs::write(debug.join(".cargo-lock"), "").unwrap();
        fs::remove_dir_all(debug.join("deps")).unwrap();
        assert!(super::recognize(&context()).unwrap().is_none());
    }
}
