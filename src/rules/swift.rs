//! Recognizes SwiftPM build directories.
use super::{Context, file};

/// Swift package manifest marker.
pub(super) const MANIFESTS: &[&str] = &["Package.swift"];

/// Matches SwiftPM build metadata, distinguishing caches from build output.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    if ctx.name != ".build" || !file(ctx.parent, "Package.swift") {
        return Ok(None);
    }
    if file(ctx.output, "build.db") {
        return Ok(Some(super::Match::cache("swift build")));
    }
    Ok(
        (file(ctx.output, "workspace-state.json") && file(ctx.output, "debug.yaml"))
            .then(|| super::Match::build("swift build")),
    )
}

#[cfg(test)]
mod tests {
    use super::recognize;
    use crate::rules::Context;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn swift_build_requires_manifest_and_swiftpm_marker() {
        let root = tempdir().unwrap();
        let project = root.path();
        let output = project.join(".build");
        fs::create_dir_all(&output).unwrap();
        fs::write(project.join("Package.swift"), "").unwrap();
        fs::write(output.join("workspace-state.json"), "").unwrap();
        fs::write(output.join("debug.yaml"), "").unwrap();
        let ctx = Context {
            parent: project,
            output: &output,
            name: ".build",
            scope: project,
        };
        assert_eq!(
            recognize(&ctx).unwrap().unwrap().nested_projects,
            super::super::NestedProjectPolicy::Protect
        );

        fs::remove_file(output.join("debug.yaml")).unwrap();
        assert!(recognize(&ctx).unwrap().is_none());
        fs::write(output.join("build.db"), "").unwrap();
        assert_eq!(
            recognize(&ctx).unwrap().unwrap().nested_projects,
            super::super::NestedProjectPolicy::IncludeContents
        );
    }
}
