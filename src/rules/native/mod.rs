//! Native toolchains: CMake, Meson, Bazel, Zig, vcpkg and Verilator outputs, libtool's
//! libraries and compiler objects.

pub(super) mod bazel_zig;
pub(crate) mod cmake;
pub(super) mod libtool;
pub(super) mod meson;
pub(crate) mod object;
pub(super) mod vcpkg;
pub(super) mod verilator;

use super::{Context, plain_relative, regular_relative};
use std::path::Path;

/// Whether `output` is the `build` directory that a tool recorded, and the recorded
/// `source` holds `manifest`, in scope. The tree may have moved since, or be a copy:
/// what counts is the way from one to the other. It leads to a source above the build
/// or beside it, never inside.
fn recorded(ctx: &Context<'_>, build: &Path, source: &Path, manifest: &str) -> bool {
    let found = build.ancestors().skip(1).find_map(|dir| {
        let below = source.strip_prefix(dir).ok()?;
        Some((build.strip_prefix(dir).ok()?, below.join(manifest)))
    });
    found.is_some_and(|(output, list)| {
        let base = ctx.output.ancestors().nth(output.components().count());
        ctx.output.ends_with(output)
            && !list.starts_with(output)
            && plain_relative(&list)
            && base.is_some_and(|dir| dir.starts_with(ctx.scope) && regular_relative(dir, &list))
    })
}
