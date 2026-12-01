//! Recognizes R CMD check result directories.
use super::{Context, file};

/// R package description marker.
pub(super) const MANIFESTS: &[&str] = &["DESCRIPTION"];

/// Matches an R check directory containing its check log.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    let hint = match ctx.name {
        _ if ctx.name.ends_with(".Rcheck")
            && file(ctx.output, "00check.log")
            && file(ctx.parent, "DESCRIPTION") =>
        {
            Some("R CMD check")
        }
        _ => None,
    };
    Ok(hint.map(super::Match::cache))
}
