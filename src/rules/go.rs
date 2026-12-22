//! Go's vendored dependencies and its module cache.
use super::{Context, Match, all, directory, file, layout};
use crate::protection::Protection;
use std::path::Path;

/// Matches a vendored `vendor/`, except those of Go itself, which the standard
/// library and the `go` command are built from.
pub(super) fn vendor(ctx: &Context<'_>) -> Option<Match> {
    let goroot = |dir: &Path| all(dir, &["src/unsafe/unsafe.go", "src/cmd/go.mod"]);
    (ctx.name == "vendor"
        && file(ctx.parent, "go.mod")
        && file(ctx.output, "modules.txt")
        && !ctx.parent.ancestors().any(goroot))
    .then(|| Match::cache("go mod vendor"))
}

/// Whether `dir` is a module cache: `pkg/mod` in a `GOPATH`, or any `GOMODCACHE`
/// whose downloads were checked against the checksum database.
pub(super) fn is_module_cache(dir: &Path) -> bool {
    directory(dir, "cache/download")
        && (layout(dir, &["pkg", "mod"]).is_some() || directory(dir, "cache/download/sumdb"))
}

/// Claims every module cache, so that no part of a read-only module in it, or of
/// a Go release that the `go` command downloaded, is mistaken for an output.
pub(super) fn module_cache(ctx: &Context<'_>) -> Option<Match> {
    is_module_cache(ctx.output)
        .then(|| Match::cache("go mod download").protected(Protection::InstalledPackage))
}
