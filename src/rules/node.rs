//! Recognizes Node.js dependency installs and selected bundler caches.
use super::{Context, Match, any, directory, file};
use std::ffi::OsStr;
use std::path::Path;

// These packages use the conventional `find-cache-dir` location
// `node_modules/.cache/<cache-name>`. Keep this an explicit allowlist: the
// directory name alone is not evidence that arbitrary user data is disposable.
const TOOL_CACHES: &[(&str, &[&str])] = &[
    ("babel-loader", &["babel-loader"]),
    ("terser-webpack-plugin", &["terser-webpack-plugin"]),
    ("webpack", &["webpack"]),
    ("eslint-loader", &["eslint-loader"]),
    ("stylelint-webpack-plugin", &["stylelint-webpack-plugin"]),
    ("storybook", &["storybook"]),
];

/// Node.js project marker.
pub(super) const MANIFESTS: &[&str] = &["package.json"];

/// Matches Node dependency installs and Parcel/Next.js generated caches.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    let (parent, output) = (ctx.parent, ctx.output);
    match ctx.name {
        ".parcel-cache" if file(output, "data.mdb") && file(output, "lock.mdb") => {
            if file(parent, "package.json") && file(parent, ".parcelrc") {
                return Ok(Some(Match::build("rerun the Parcel build")));
            }
        }
        "webpack"
            if parent.ends_with(".next/cache")
                && parent
                    .parent()
                    .and_then(|next| next.parent())
                    .is_some_and(|project| {
                        file(output, "client-production/index.pack")
                            && file(project, "package.json")
                            && any(
                                project,
                                &["next.config.js", "next.config.mjs", "next.config.ts"],
                            )
                            && file(project, ".next/BUILD_ID")
                    }) =>
        {
            return Ok(Some(Match::build("rerun the Next.js webpack build")));
        }
        _ => {}
    }

    if ctx.name != "node_modules" || !file(parent, "package.json") {
        return Ok(None);
    }
    for (lockfile, install_marker, hint) in [
        ("package-lock.json", ".package-lock.json", "npm ci"),
        ("npm-shrinkwrap.json", ".package-lock.json", "npm ci"),
        ("yarn.lock", ".yarn-state.yml", "yarn install --immutable"),
        (
            "pnpm-lock.yaml",
            ".modules.yaml",
            "pnpm install --frozen-lockfile",
        ),
        (
            "yarn.lock",
            ".yarn-integrity",
            "yarn install --frozen-lockfile (Yarn Classic)",
        ),
    ] {
        if file(parent, lockfile) && file(output, install_marker) {
            return Ok(Some(Match::cache(hint)));
        }
    }
    if file(parent, "bun.lock") && directory(output, ".bun/node_modules") {
        // Bun's isolated linker stores registry packages under .bun/name@version/node_modules/name.
        // A lockfile alone says nothing about who built this particular install.
        for entry in std::fs::read_dir(output.join(".bun"))? {
            let entry = entry?;
            let basename = entry.file_name();
            if entry.file_type()?.is_dir()
                && let Some((package, version)) = basename.to_str().and_then(|s| s.rsplit_once('@'))
                && !version.is_empty()
                && !package.is_empty()
                && package != "."
                && package != ".."
                && package
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                && file(
                    &entry.path(),
                    &format!("node_modules/{package}/package.json"),
                )
            {
                return Ok(Some(Match::cache("bun install --frozen-lockfile")));
            }
        }
    }
    Ok(None)
}

/// Scoped project-local cache recognition. The candidate must be directly
/// inside the cache directory, and ownership is the manifest immediately
/// above that candidate's `node_modules`.
pub(super) fn tool_cache(ctx: &Context<'_>) -> Option<Match> {
    let (parent, output, scope) = (ctx.parent, ctx.output, ctx.scope);
    let name = output.file_name()?.to_str()?;
    if let Some(project) = tool_cache_project(parent) {
        if project.starts_with(scope) {
            return TOOL_CACHES
                .iter()
                .any(|(dependency, names)| {
                    names.contains(&name) && package_has_dependency(project, dependency)
                })
                .then(|| Match::cache("rerun the Node.js build or tool"));
        }
        return None;
    }

    // The scanner candidate is the deps directory, not its metadata file.
    if name == "deps" && parent.ends_with("node_modules/.vite") && file(output, "_metadata.json") {
        let nm = parent.parent()?;
        if nm.file_name()? != "node_modules" {
            return None;
        }
        let project = nm.parent()?;
        return (project.starts_with(scope) && package_has_dependency(project, "vite"))
            .then(|| Match::cache("rerun the Vite dependency optimizer"));
    }
    None
}

/// Return the project owning a conventional `node_modules/.cache` directory.
fn tool_cache_project(cache: &Path) -> Option<&Path> {
    if cache.file_name()? != ".cache" {
        return None;
    }
    let node_modules = cache.parent()?;
    if node_modules.file_name()? != "node_modules" {
        return None;
    }
    node_modules.parent()
}

/// Match only conventional cache locations, backed by an exact direct
/// dependency declaration in the nearest package manifest.
fn package_has_dependency(project: &Path, package: &str) -> bool {
    let path = project.join("package.json");
    let Some(bytes) = crate::file_io::read_regular(&path, 1024 * 1024) else {
        return false;
    };
    let Ok(manifest) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    ["dependencies", "devDependencies", "optionalDependencies"]
        .iter()
        .any(|section| {
            manifest[section]
                .get(package)
                .is_some_and(|value| value.is_string())
        })
}

/// Identifies lint caches and TypeScript incremental state for manual review.
pub(super) fn review_file(name: &OsStr) -> bool {
    name == ".eslintcache"
        || name == ".stylelintcache"
        || name.as_encoded_bytes().ends_with(b".tsbuildinfo")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::recognize_in_scope;
    use std::fs;

    #[test]
    fn named_lint_caches_and_incremental_typescript_state_are_review_only() {
        for name in [".eslintcache", ".stylelintcache", "tsconfig.tsbuildinfo"] {
            assert!(review_file(OsStr::new(name)));
        }
        for name in ["eslint.config.js", "stylelint.config.js", "tsbuildinfo.txt"] {
            assert!(!review_file(OsStr::new(name)));
        }
    }

    #[test]
    fn tool_caches_require_exact_dependency_and_conventional_location() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let cache = root.join("node_modules/.cache/webpack");
        fs::create_dir_all(&cache).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"devDependencies":{"webpack":"^5"}}"#,
        )
        .unwrap();
        assert_eq!(
            recognize_in_scope(cache.parent().unwrap(), &cache, root).unwrap(),
            Some(Match::cache("rerun the Node.js build or tool"))
        );

        fs::write(
            root.join("package.json"),
            r#"{"dependencies":{"webpack":"^5"}}"#,
        )
        .unwrap();
        let nested = root.join("packages/app/node_modules/.cache/webpack");
        fs::create_dir_all(&nested).unwrap();
        fs::write(
            root.join("packages/app/package.json"),
            r#"{"dependencies":{"webpack":"^5"}}"#,
        )
        .unwrap();
        assert!(
            recognize_in_scope(nested.parent().unwrap(), &nested, root)
                .unwrap()
                .is_some()
        );

        let counterfeit = root.join("node_modules/.cache/user-data");
        fs::create_dir(&counterfeit).unwrap();
        assert_eq!(
            recognize_in_scope(counterfeit.parent().unwrap(), &counterfeit, root).unwrap(),
            None
        );
    }

    #[test]
    fn vite_metadata_is_not_matched_outside_documented_path_or_without_manifest() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let deps = root.join("node_modules/.vite/deps");
        fs::create_dir_all(&deps).unwrap();
        fs::write(deps.join("_metadata.json"), "{}").unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"devDependencies":{"vite":"^5"}}"#,
        )
        .unwrap();
        let recognize_deps = || recognize_in_scope(deps.parent().unwrap(), &deps, root).unwrap();
        assert!(recognize_deps().is_some());
        fs::write(root.join("package.json"), "{}").unwrap();
        assert!(recognize_deps().is_none());
    }

    #[test]
    fn parcel_cache_requires_project_config_and_both_lmdb_markers() {
        let project = tempfile::tempdir().unwrap();
        let parent = project.path();
        let output = parent.join(".parcel-cache");
        fs::create_dir(&output).unwrap();
        fs::write(parent.join("package.json"), "{}").unwrap();
        fs::write(output.join("data.mdb"), "").unwrap();
        fs::write(output.join("lock.mdb"), "").unwrap();
        let ctx = Context {
            parent,
            output: &output,
            name: ".parcel-cache",
            scope: parent,
        };
        assert_eq!(recognize(&ctx).unwrap(), None);
        fs::write(parent.join(".parcelrc"), "{}").unwrap();
        assert_eq!(
            recognize(&ctx).unwrap(),
            Some(Match::build("rerun the Parcel build"))
        );
        fs::remove_file(output.join("lock.mdb")).unwrap();
        assert_eq!(recognize(&ctx).unwrap(), None);
    }

    #[test]
    fn next_matches_only_the_webpack_cache_in_a_confirmed_build() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let parent = root.join(".next/cache");
        let output = parent.join("webpack");
        fs::create_dir_all(output.join("client-production")).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        fs::write(root.join("next.config.ts"), "").unwrap();
        fs::write(output.join("client-production/index.pack"), "").unwrap();
        assert_eq!(super::super::recognize(&parent, &output).unwrap(), None);
        fs::write(root.join(".next/BUILD_ID"), "example").unwrap();
        assert_eq!(
            super::super::recognize(&parent, &output).unwrap(),
            Some(Match::build("rerun the Next.js webpack build"))
        );
        assert_eq!(
            super::super::recognize(root, &root.join(".next")).unwrap(),
            None
        );
        assert_eq!(
            super::super::recognize(&root.join(".next"), &parent).unwrap(),
            None
        );
    }
}
