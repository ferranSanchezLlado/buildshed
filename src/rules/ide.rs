//! Narrow project-local signatures for Xcode and native MSBuild intermediates.
use super::{Context, Match, file, layout, owner};
use std::path::Path;

/// Recognize Xcode build data tied to project evidence inside the scan scope.
pub(super) fn xcode_build_data(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    Ok(
        (ctx.parent.starts_with(ctx.scope) && ctx.name == "XCBuildData" && xcode(ctx))
            .then(|| Match::build("rebuild the Xcode project")),
    )
}

/// Recognize Visual C++ tracking logs tied to project evidence inside the scan scope.
pub(super) fn msbuild_logs(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    Ok(
        (ctx.parent.starts_with(ctx.scope) && ctx.name.ends_with(".tlog") && msbuild(ctx))
            .then(|| Match::build("rebuild the Visual C++ project")),
    )
}

fn xcode(ctx: &Context<'_>) -> bool {
    // XCBuildData contains the build database and per-target .xcbuilddata
    // manifests. Do not rely on info.plist, which is not a stable marker.
    let Some(derived) = layout(ctx.parent, &["Build", "Intermediates.noindex"]) else {
        return false;
    };
    !derived
        .ancestors()
        .any(|p| p.ends_with("Library/Developer/Xcode/DerivedData"))
        && derived
            .parent()
            .is_some_and(|p| p.starts_with(ctx.scope) && xcode_project_at(p))
        && file(ctx.output, "build.db")
        && has_build_manifest(ctx.output)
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

fn msbuild(ctx: &Context<'_>) -> bool {
    let Some(stem) = ctx.name.strip_suffix(".tlog") else {
        return false;
    };
    let manifest = format!("{stem}.vcxproj");
    file(ctx.output, "CL.read.1.tlog")
        && file(ctx.output, "CL.write.1.tlog")
        && owner(ctx.parent, ctx.scope, &[&manifest]).is_some()
}
