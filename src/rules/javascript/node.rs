//! What Node.js frameworks, bundlers and task runners build and cache.
use crate::protection::Protection;
use crate::rules::{
    Context, Match, all, any, directory, file, holds, holds_only, layout, lower_hex, owner,
    read_json, read_text,
};
use serde_json::Value;
use std::{ffi::OsStr, fs, io, path::Path};

// These packages use the conventional `find-cache-dir` location
// `node_modules/.cache/<package>`. Keep this an explicit allowlist: the
// directory name alone is not evidence that arbitrary user data is disposable.
const TOOL_CACHES: &[&str] = &[
    "babel-loader",
    "terser-webpack-plugin",
    "webpack",
    "eslint-loader",
    "stylelint-webpack-plugin",
    "storybook",
];

pub(crate) const DOCUSAURUS: &[&str] = &[
    "docusaurus.config.ts",
    "docusaurus.config.js",
    "docusaurus.config.mjs",
    "docusaurus.config.cjs",
];

/// Matches what frameworks and other tools build and cache.
pub(crate) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    let (parent, output) = (ctx.parent, ctx.output);
    Ok(match ctx.name {
        ".parcel-cache"
            if file(output, "data.mdb")
                && file(output, "lock.mdb")
                && file(parent, "package.json")
                && (file(parent, ".parcelrc") || package_has_dependency(parent, "parcel")) =>
        {
            Some(Match::build("rerun the Parcel build"))
        }
        ".next" if next_output(parent, output) => Some(Match::cache("next build or next dev")),
        "cache"
            if ctx
                .project(&[".turbo"])
                .is_some_and(|project| any(project, &["turbo.json", "turbo.jsonc"]))
                && turbo_artifacts(output)? =>
        {
            Some(Match::cache("rerun the turbo tasks"))
        }
        "cache"
            if ctx
                .project(&[".angular"])
                .is_some_and(|project| file(project, "angular.json"))
                && holds(output, |path| path.ends_with(".tsbuildinfo"), 4) =>
        {
            Some(Match::cache("ng build or ng serve"))
        }
        // The database in `workspace-data` names what `cache` holds. Without the latter
        // alone, Nx reports success and restores nothing.
        ".nx"
            if file(parent, "nx.json")
                && directory(output, "cache/terminalOutputs")
                && holds_only(output, |name| matches!(name, "cache" | "workspace-data")) =>
        {
            Some(Match::cache("rerun the Nx tasks"))
        }
        // Its application may hold a `package.json` of its own.
        name if name.ends_with("-unpacked") && electron_builder(ctx) => {
            let only = !packaged(parent, output);
            let found = Match::cache("rerun electron-builder");
            Some(found.protected_if(only, Protection::ReleaseBuild))
        }
        "webpack"
            if file(output, "client-production/index.pack")
                && layout(parent, &[".next", "cache"]).is_some_and(|project| {
                    file(project, "package.json")
                        && any(
                            project,
                            &["next.config.js", "next.config.mjs", "next.config.ts"],
                        )
                        && file(project, ".next/BUILD_ID")
                }) =>
        {
            Some(Match::build("rerun the Next.js webpack build"))
        }
        "out" if next_export(parent, output) => {
            let hint = "next build with the settings of a static export";
            Some(Match::build(hint).first())
        }
        // `docusaurus build` empties it first.
        "build"
            if any(parent, DOCUSAURUS)
                && read_text(&output.join("404.html"), 1024 * 1024)
                    .is_some_and(|page| page.contains("content=\"Docusaurus v")) =>
        {
            Some(Match::build("docusaurus build"))
        }
        _ => None,
    })
}

/// Tests that a tool recorded the canonical path `dir` in `value`.
pub(super) fn is_path(value: &Value, dir: &Path) -> bool {
    let recorded = value.as_str().map(Path::new);
    recorded.is_some_and(|path| path.canonicalize().is_ok_and(|path| path == dir))
}

/// Tests for a nonempty directory of nothing but Turborepo's cached task
/// outputs, each named after the 16-digit hash of its task.
fn turbo_artifacts(output: &Path) -> io::Result<bool> {
    let mut found = false;
    for entry in fs::read_dir(output)? {
        let name = entry?.file_name();
        let parts = name.to_str().and_then(|name| name.split_at_checked(16));
        if !parts.is_some_and(|(hash, kind)| {
            lower_hex(hash.as_bytes(), 16)
                && matches!(kind, ".tar.zst" | "-meta.json" | "-manifest.json")
        }) {
            return Ok(false);
        }
        found = true;
    }
    Ok(found)
}

/// Tests for the output of `next build`, or of `next dev` since Next.js 16.
///
/// By default `next build` itself empties `.next` apart from its own caches, so
/// nothing else can be kept there. A deployed copy, such as `.next/standalone`,
/// has the same manifest and output but cannot rebuild it: its `app/` is
/// missing or holds only data that the pages read, so look for their source.
fn next_output(project: &Path, output: &Path) -> bool {
    let built = [
        "server/",
        "BUILD_ID",
        "routes-manifest.json",
        "required-server-files.json",
    ];
    let served = ["dev/server/", "dev/build-manifest.json"];
    (all(output, &built) || all(output, &served))
        && package_has_dependency(project, "next")
        && [
            ("app", is_route as fn(&Path) -> bool),
            ("src/app", is_route),
            ("pages", is_script),
            ("src/pages", is_script),
        ]
        .iter()
        .any(|&(dir, wanted)| directory(project, dir) && holds(&project.join(dir), wanted, 4))
}

/// What electron-builder makes of an unpacked application for Windows, for Linux, and
/// for either.
const WINDOWS: &[&str] = &[".exe", ".msi", ".appx"];
const LINUX: &[&str] = &[".AppImage", ".deb", ".rpm", ".snap", ".flatpak", ".pacman"];
const ARCHIVES: &[&str] = &[".zip", ".7z", ".gz", ".xz"];

/// Whether `dir` holds an installer for the system of the application in `unpacked`, and
/// newer than it. Without one, as with `--dir`, that is all there is of its version.
fn packaged(dir: &Path, unpacked: &Path) -> bool {
    let written = |path: &Path| path.metadata().ok()?.modified().ok();
    let own = ["app.asar", "app"].map(|name| written(&unpacked.join("resources").join(name)));
    let application = own.into_iter().flatten().max();
    let windows = unpacked
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"win"));
    let installers = if windows { WINDOWS } else { LINUX };
    let newer = |path: &Path| {
        let name = path.to_string_lossy();
        let mut kinds = installers.iter().chain(ARCHIVES);
        kinds.any(|kind| name.ends_with(kind)) && written(path) >= application
    };
    application.is_some() && holds(dir, newer, 0)
}

/// Tests for an application that electron-builder put together, in `dist` or another
/// directory with its log.
fn electron_builder(ctx: &Context<'_>) -> bool {
    let logs = ["builder-debug.yml", "builder-effective-config.yaml"];
    any(ctx.parent, &logs)
        && all(
            ctx.output,
            &["LICENSE.electron.txt", "resources.pak", "resources/"],
        )
        && owner(ctx.parent, ctx.scope, &["package.json"])
            .is_some_and(|project| package_has_dependency(project, "electron-builder"))
}

/// Tests for the static export of the build in `.next`, which records its directory
/// and has its ID in there too, unless something else has replaced the export.
fn next_export(project: &Path, output: &Path) -> bool {
    let build = project.join(".next");
    read_json(&build.join("export-detail.json"), 64 * 1024)
        .is_some_and(|export| export["success"] == true && is_path(&export["outDirectory"], output))
        && read_text(&build.join("BUILD_ID"), 1024)
            .is_some_and(|id| file(output, &format!("_next/static/{id}/_buildManifest.js")))
        && next_output(project, &build)
}

fn is_script(path: &Path) -> bool {
    let extension = path.extension().and_then(OsStr::to_str);
    matches!(extension, Some("js" | "jsx" | "ts" | "tsx"))
}

/// Tests for a file that the App Router compiles; others may be mere data.
fn is_route(path: &Path) -> bool {
    let stem = path.file_stem().and_then(OsStr::to_str);
    is_script(path) && matches!(stem, Some("page" | "layout" | "route"))
}

/// Matches an allowlisted tool cache or Vite's dependency cache.
///
/// The candidate must sit directly inside the cache directory, and the manifest
/// immediately above that `node_modules` must declare the tool.
pub(crate) fn tool_cache(ctx: &Context<'_>) -> Option<Match> {
    if let Some(project) = ctx.project(&["node_modules", ".cache"]) {
        return (TOOL_CACHES.contains(&ctx.name) && package_has_dependency(project, ctx.name))
            .then(|| Match::cache("rerun the Node.js build or tool"));
    }

    // The scanner candidate is the deps directory, not its metadata file.
    let project = ctx.project(&["node_modules", ".vite"])?;
    (ctx.name == "deps"
        && file(ctx.output, "_metadata.json")
        && package_has_dependency(project, "vite"))
    .then(|| Match::cache("rerun the Vite dependency optimizer"))
}

/// Checks for a direct dependency on `package` in the project's manifest.
pub(crate) fn package_has_dependency(project: &Path, package: &str) -> bool {
    let Some(manifest) = read_json(&project.join("package.json"), 1024 * 1024) else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::tests::{matched, write};
    use std::fs;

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
            matched(&cache, root),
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
        assert!(matched(&nested, root).is_some());

        let counterfeit = root.join("node_modules/.cache/user-data");
        fs::create_dir(&counterfeit).unwrap();
        assert_eq!(matched(&counterfeit, root), None);
    }

    #[test]
    fn turbo_cache_needs_only_artifacts_and_an_in_scope_config() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let state = root.join(".turbo");
        let output = state.join("cache");
        fs::create_dir_all(&output).unwrap();
        fs::write(root.join("turbo.jsonc"), "").unwrap();
        fs::write(state.join("config.json"), "{}").unwrap();
        assert_eq!(matched(&output, root), None);
        for name in [
            "de1a4d6b8aa29f90.tar.zst",
            "de1a4d6b8aa29f90-meta.json",
            "de1a4d6b8aa29f90-manifest.json",
        ] {
            fs::write(output.join(name), "").unwrap();
        }
        assert_eq!(
            matched(&output, root),
            Some(Match::cache("rerun the turbo tasks"))
        );
        assert_eq!(matched(&output, &state), None);
        assert_eq!(matched(&state, root), None);
        fs::write(output.join("notes.txt"), "").unwrap();
        assert_eq!(matched(&output, root), None);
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
        let recognize_deps = || matched(&deps, root);
        assert!(recognize_deps().is_some());
        fs::write(root.join("package.json"), "{}").unwrap();
        assert!(recognize_deps().is_none());
    }

    #[test]
    fn parcel_cache_requires_its_project_and_both_lmdb_markers() {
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
        let expected = Some(Match::build("rerun the Parcel build"));
        let parcel = r#"{"devDependencies":{"parcel":"^2"}}"#;
        fs::write(parent.join("package.json"), parcel).unwrap();
        assert_eq!(recognize(&ctx).unwrap(), expected);
        fs::write(parent.join("package.json"), "{}").unwrap();
        fs::write(parent.join(".parcelrc"), "{}").unwrap();
        assert_eq!(recognize(&ctx).unwrap(), expected);
        fs::remove_file(output.join("lock.mdb")).unwrap();
        assert_eq!(recognize(&ctx).unwrap(), None);
    }

    #[test]
    fn next_output_requires_build_markers_page_sources_and_the_dependency() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let output = root.join(".next");
        let manifest = root.join("package.json");
        let next = r#"{"dependencies":{"next":"^16"}}"#;
        let layout = root.join("src/app/[lang]/layout.tsx");
        fs::write(&manifest, next).unwrap();
        write(&layout, "");
        fs::create_dir_all(output.join("server")).unwrap();
        let decide = || matched(&output, root);
        let expected = Some(Match::cache("next build or next dev"));
        for marker in [
            "BUILD_ID",
            "routes-manifest.json",
            "required-server-files.json",
        ] {
            assert_eq!(decide(), None, "before {marker}");
            fs::write(output.join(marker), "").unwrap();
        }
        assert_eq!(decide(), expected);

        // `next dev` alone.
        fs::remove_file(output.join("BUILD_ID")).unwrap();
        fs::create_dir_all(output.join("dev/server")).unwrap();
        assert_eq!(decide(), None);
        fs::write(output.join("dev/build-manifest.json"), "{}").unwrap();
        assert_eq!(decide(), expected);

        fs::write(&manifest, r#"{"dependencies":{"next-auth":"^5"}}"#).unwrap();
        assert_eq!(decide(), None);
        fs::write(&manifest, next).unwrap();

        // A deployment: its directories are empty or hold what the pages read.
        fs::remove_file(&layout).unwrap();
        fs::create_dir_all(root.join("app/blog/posts")).unwrap();
        fs::create_dir(root.join("pages")).unwrap();
        assert_eq!(decide(), None);
        fs::write(root.join("app/blog/posts/page.mdx"), "").unwrap();
        fs::write(root.join("app/blog/posts/data.js"), "").unwrap();
        fs::write(root.join("pages/about.mdx"), "").unwrap();
        assert_eq!(decide(), None);
        fs::write(root.join("pages/index.jsx"), "").unwrap();
        assert_eq!(decide(), expected);
    }

    #[test]
    fn next_matches_only_the_webpack_cache_without_a_direct_dependency() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let parent = root.join(".next/cache");
        let output = parent.join("webpack");
        fs::create_dir_all(output.join("client-production")).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        fs::write(root.join("next.config.ts"), "").unwrap();
        fs::write(output.join("client-production/index.pack"), "").unwrap();
        assert_eq!(matched(&output, &parent), None);
        fs::write(root.join(".next/BUILD_ID"), "example").unwrap();
        assert_eq!(
            matched(&output, &parent),
            Some(Match::build("rerun the Next.js webpack build"))
        );
        assert_eq!(matched(&root.join(".next"), root), None);
        assert_eq!(matched(&parent, &root.join(".next")), None);
    }
}
