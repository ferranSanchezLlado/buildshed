//! Recognizes Go's populated vendoring directory.
use super::{Context, file};

/// Go module marker.
pub(super) const MANIFESTS: &[&str] = &["go.mod"];

/// Matches a `vendor` tree containing Go's generated module inventory.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    Ok(
        (ctx.name == "vendor" && file(ctx.parent, "go.mod") && file(ctx.output, "modules.txt"))
            .then(|| super::Match::cache("go mod vendor")),
    )
}
