//! Recognizes Node.js dependency installs and selected bundler caches.
use super::{Context, Match, any, file};
use std::ffi::OsStr;

/// Node.js project marker.
pub(super) const MANIFESTS: &[&str] = &["package.json"];

/// Matches Node dependency installs and Parcel/Next.js generated caches.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    let (parent, output) = (ctx.parent, ctx.output);
    match ctx.name {
        ".parcel-cache"
            if file(parent, "package.json")
                && file(parent, ".parcelrc")
                && file(output, "data.mdb")
                && file(output, "lock.mdb") =>
        {
            return Ok(Some(Match::build("rerun the Parcel build")));
        }
        "webpack"
            if parent.ends_with(".next/cache")
                && parent
                    .parent()
                    .and_then(|next| next.parent())
                    .is_some_and(|project| {
                        file(project, "package.json")
                            && any(
                                project,
                                &["next.config.js", "next.config.mjs", "next.config.ts"],
                            )
                            && file(project, ".next/BUILD_ID")
                    })
                && file(output, "client-production/index.pack") =>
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
    Ok(None)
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
