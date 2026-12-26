//! Project-local Bazel build output and Zig build caches.

use crate::protection::Protection;
use crate::rules::{Context, Match, any, directory, file, hex, owner};
use std::{fs, io, io::Read, path::Path};

const BAZEL_MANIFESTS: &[&str] = &["MODULE.bazel", "REPO.bazel", "WORKSPACE.bazel", "WORKSPACE"];

/// Matches a project's local Zig cache, never the global one.
pub(crate) fn zig(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    let named = matches!(ctx.name, ".zig-cache" | "zig-cache");
    Ok(
        (named && ctx.parent.starts_with(ctx.scope) && zig_cache(ctx)?).then(|| {
            // The inputs that `zig build --fuzz` found are nowhere else.
            Match::build("zig build")
                .protected_if(directory(ctx.output, "f"), Protection::LocalData)
        }),
    )
}

/// Matches `bazel-out` inside an output base that names this workspace.
pub(crate) fn bazel(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    Ok((ctx.name == "bazel-out" && bazel_output(ctx)?)
        .then(|| Match::build("rerun the project's Bazel build")))
}

fn zig_cache(ctx: &Context<'_>) -> io::Result<bool> {
    // Both the global and the local cache have hash manifests and output buckets.
    // A project build runner is generated in the local cache. Builtin modules
    // and packages indicate a global cache mixed into that local cache.
    if !file(ctx.parent, "build.zig")
        || !directory(ctx.output, "h")
        || !directory(ctx.output, "o")
        || crate::fs::present(&ctx.output.join("b"))?
        || crate::fs::present(&ctx.output.join("p"))?
    {
        return Ok(false);
    }
    // Each manifest style admits only the runner of the same Zig releases.
    let (mut legacy, mut current) = (false, false);
    for entry in fs::read_dir(ctx.output.join("h"))? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        let style = match name.strip_suffix(b".txt") {
            Some(stem) if hex(stem, 32) => &mut legacy,
            None if hex(name, 32) => &mut current,
            _ => continue,
        };
        if !*style && entry.file_type()?.is_file() {
            *style = true;
        }
    }
    let runners: &[&str] = match (legacy, current) {
        (false, false) => return Ok(false),
        (true, false) => ZIG_RUNNERS,
        (false, true) => ZIG_CONFIGURERS,
        (true, true) => &["build", "build.exe", "configurer", "configurer.exe"],
    };
    zig_build_runner(&ctx.output.join("o"), runners)
}

/// The build runner beside `h/<hash>.txt` manifests, through Zig 0.16.
const ZIG_RUNNERS: &[&str] = &["build", "build.exe"];
/// The build runner beside bare `h/<hash>` manifests, from Zig 0.17.
const ZIG_CONFIGURERS: &[&str] = &["configurer", "configurer.exe"];

/// Requires a compiled build runner and no runtime libraries from a global cache.
fn zig_build_runner(outputs: &Path, runners: &[&str]) -> io::Result<bool> {
    let mut has_runner = false;
    for entry in fs::read_dir(outputs)? {
        let entry = entry?;
        if !hex(entry.file_name().as_encoded_bytes(), 32) || !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path();
        // Older Zig releases also put compiled runtime libraries in the
        // global cache, but may not have a separate builtin-module directory.
        if any(&path, &["libcompiler_rt.a", "compiler_rt.lib"]) {
            return Ok(false);
        }
        has_runner = has_runner || any(&path, runners);
    }
    Ok(has_runner)
}

fn bazel_output(ctx: &Context<'_>) -> io::Result<bool> {
    let Some(output_base) = ctx.project(&["execroot", "*"]) else {
        return Ok(false);
    };
    if !file(ctx.output, "stable-status.txt") || !file(ctx.output, "volatile-status.txt") {
        return Ok(false);
    }
    let Some(workspace) = output_base
        .parent()
        .and_then(|base| owner(base, ctx.scope, BAZEL_MANIFESTS))
    else {
        return Ok(false);
    };
    // Bazel's BlazeWorkspace writes the owning workspace path, without a
    // newline, to this marker. Compare directly; never resolve a convenience
    // symlink or use the marker as a filesystem path.
    let marker = "DO_NOT_BUILD_HERE";
    if !file(output_base, marker) {
        return Ok(false);
    }
    let workspace_path = workspace.as_os_str().as_encoded_bytes();
    let mut recorded_path = Vec::new();
    crate::fs::open_regular(&output_base.join(marker))?
        .take(workspace_path.len() as u64 + 1)
        .read_to_end(&mut recorded_path)?;
    if recorded_path != workspace_path {
        return Ok(false);
    }

    // Leave daemon-managed output alone until Bazel has shut down. Refuse to
    // inspect server state through a link or other non-directory.
    let daemon_state = if directory(output_base, "server") {
        output_base.join("server/server.pid.txt")
    } else {
        output_base.join("server")
    };
    Ok(!crate::fs::present(&daemon_state)?)
}
