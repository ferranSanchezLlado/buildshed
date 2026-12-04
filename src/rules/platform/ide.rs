//! Project-local Xcode build data and native MSBuild tracking logs.
use crate::rules::{Context, Match, file, layout, owner};
use std::path::Path;

/// Matches `XCBuildData` under a project-local `Build/Intermediates.noindex`.
///
/// It holds the build database and per-target `.xcbuilddata` manifests;
/// `info.plist` is not a stable marker.
pub(crate) fn xcode(ctx: &Context<'_>) -> Option<Match> {
    if !ctx.parent.starts_with(ctx.scope) || ctx.name != "XCBuildData" {
        return None;
    }
    let derived = layout(ctx.parent, &["Build", "Intermediates.noindex"])?;
    (!derived
        .ancestors()
        .any(|p| p.ends_with("Library/Developer/Xcode/DerivedData"))
        && derived
            .parent()
            .is_some_and(|p| p.starts_with(ctx.scope) && xcode_project_at(p))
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

fn has_build_manifest(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        entry.file_type().is_ok_and(|kind| kind.is_dir())
            && name.as_encoded_bytes().ends_with(b".xcbuilddata")
            && file(&entry.path(), "manifest.json")
    })
}

/// Looks for an `.xcodeproj` or `.xcworkspace` bundle directly in `dir`.
fn xcode_project_at(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        let name = entry.file_name();
        let Ok(kind) = entry.file_type() else {
            return false;
        };
        kind.is_dir()
            && ((name.as_encoded_bytes().ends_with(b".xcodeproj")
                && file(&path, "project.pbxproj"))
                || (name.as_encoded_bytes().ends_with(b".xcworkspace")
                    && file(&path, "contents.xcworkspacedata")))
    })
}
