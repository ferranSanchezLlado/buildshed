//! Native toolchains: CMake, Meson, Bazel and Zig outputs, and compiler objects.

pub(super) mod bazel_zig;
pub(super) mod cmake;
pub(super) mod meson;
pub(crate) mod object;
