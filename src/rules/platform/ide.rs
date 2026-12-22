//! Project-local Xcode build data and native MSBuild tracking logs.
use crate::rules::{Context, Match, file, holds, owner};
use std::path::Path;

/// Matches `XCBuildData` under a project-local `Build/Intermediates.noindex`.
///
/// It holds the build database and per-target `.xcbuilddata` manifests;
/// `info.plist` is not a stable marker.
pub(crate) fn xcode(ctx: &Context<'_>) -> Option<Match> {
    if !ctx.parent.starts_with(ctx.scope) || ctx.name != "XCBuildData" {
        return None;
    }
    let project = ctx.project(&["*", "Build", "Intermediates.noindex"])?;
    (!ctx
        .parent
        .ancestors()
        .any(|dir| dir.ends_with("Library/Developer/Xcode/DerivedData"))
        && xcode_project_at(project)
        && file(ctx.output, "build.db")
        && has_build_manifest(ctx.output))
    .then(|| Match::build("rebuild the Xcode project"))
}

/// Matches a `NAME.tlog` directory of Visual C++ logs owned by `NAME.vcxproj` in scope.
pub(crate) fn msbuild(ctx: &Context<'_>) -> Option<Match> {
    if !ctx.parent.starts_with(ctx.scope) {
        return None;
    }
    let stem = ctx.name.strip_suffix(".tlog")?;
    let manifest = format!("{stem}.vcxproj");
    (file(ctx.output, "CL.read.1.tlog")
        && file(ctx.output, "CL.write.1.tlog")
        && owner(ctx.parent, ctx.scope, &[&manifest]).is_some())
    .then(|| Match::build("rebuild the Visual C++ project"))
}

/// Tests for a `NAME.xcbuilddata/manifest.json` directly in `dir`.
fn has_build_manifest(dir: &Path) -> bool {
    holds(dir, |path| inside(path, "manifest.json", ".xcbuilddata"), 1)
}

/// Tests for an `.xcodeproj` or `.xcworkspace` bundle directly in `dir`.
fn xcode_project_at(dir: &Path) -> bool {
    let project = |path: &Path| {
        inside(path, "project.pbxproj", ".xcodeproj")
            || inside(path, "contents.xcworkspacedata", ".xcworkspace")
    };
    holds(dir, project, 1)
}

/// Tests whether `path` is `name` in a directory named `*suffix`.
fn inside(path: &Path, name: &str, suffix: &str) -> bool {
    path.ends_with(name)
        && path.parent().is_some_and(|dir| {
            dir.as_os_str()
                .as_encoded_bytes()
                .ends_with(suffix.as_bytes())
        })
}
