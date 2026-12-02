//! Narrow project-local signatures for Xcode and native MSBuild intermediates.
use super::{Context, Match, file};
use std::path::Path;

/// Recognize only generated intermediate data tied to project evidence inside the scan scope.
pub(super) fn recognize(ctx: &Context<'_>, scope: &Path) -> crate::Result<Option<Match>> {
    if !ctx.parent.starts_with(scope) {
        return Ok(None);
    }

    let hint = match ctx.name {
        "XCBuildData" if xcode(ctx, scope) => "rebuild the Xcode project",
        name if name.ends_with(".tlog") && msbuild(ctx, scope) => "rebuild the Visual C++ project",
        _ => return Ok(None),
    };
    Ok(Some(Match::build(hint)))
}

fn xcode(ctx: &Context<'_>, scope: &Path) -> bool {
    // XCBuildData contains the build database and per-target .xcbuilddata
    // manifests. Do not rely on info.plist, which is not a stable marker.
    if !ctx.parent.ends_with("Build/Intermediates.noindex") {
        return false;
    }
    let Some(derived) = ctx.parent.parent().and_then(Path::parent) else {
        return false;
    };
    !derived
        .ancestors()
        .any(|p| p.ends_with("Library/Developer/Xcode/DerivedData"))
        && derived
            .parent()
            .is_some_and(|p| p.starts_with(scope) && xcode_project_at(p))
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

fn msbuild(ctx: &Context<'_>, scope: &Path) -> bool {
    let Some(stem) = ctx.name.strip_suffix(".tlog") else {
        return false;
    };
    let manifest = format!("{stem}.vcxproj");
    file(ctx.output, "CL.read.1.tlog")
        && file(ctx.output, "CL.write.1.tlog")
        && ctx
            .parent
            .ancestors()
            .take_while(|p| p.starts_with(scope))
            .any(|p| file(p, &manifest))
}
