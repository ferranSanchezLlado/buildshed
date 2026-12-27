#[path = "../common/mod.rs"]
mod common;

mod bazel_zig;
mod cache_tags;
mod catalog_outputs;
mod cmake;
mod dotnet;
mod dune;
#[cfg(unix)]
mod ide;
mod julia;
mod jvm_outputs;
mod language_outputs;
mod libtool;
mod node;
mod npm_cache;
mod pre_commit;
mod python_cache;
mod python_tools;
mod solidity;
mod terraform;
mod toolchains;
mod typescript;
