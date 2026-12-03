//! Recognizes Autoconf's generated cache directory.
use super::{Context, any, file};

/// Project input files used to identify Autoconf projects.
pub(super) const MANIFESTS: &[&str] = &["configure.ac", "configure.in"];

/// Matches an `autom4te.cache` directory containing Autoconf cache requests.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    Ok((ctx.name == "autom4te.cache"
        && any(ctx.parent, &["configure.ac", "configure.in"])
        && file(ctx.output, "requests"))
    .then(|| super::Match::cache("autoreconf with the project's options")))
}
