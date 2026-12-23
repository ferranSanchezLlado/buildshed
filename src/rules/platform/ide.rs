//! Project-local Xcode build data and native MSBuild tracking logs.
use crate::rules::{Context, Match, ancestors_in_scope, any, file};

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
        && any(
            project,
            &[
                "*.xcodeproj/project.pbxproj",
                "*.xcworkspace/contents.xcworkspacedata",
            ],
        )
        && file(ctx.output, "build.db")
        && any(ctx.output, &["*.xcbuilddata/manifest.json"]))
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
        && ancestors_in_scope(ctx.parent, ctx.scope).any(|dir| file(dir, &manifest)))
    .then(|| Match::build("rebuild the Visual C++ project"))
}
