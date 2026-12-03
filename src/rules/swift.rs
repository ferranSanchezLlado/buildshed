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
