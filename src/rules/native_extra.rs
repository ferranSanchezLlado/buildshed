//! Project-local Bazel build output and Zig build cache signatures.

use super::{Context, Match, any, directory, file};
use std::{fs, io, io::Read, path::Path};

const BAZEL_MANIFESTS: &[&str] = &["MODULE.bazel", "REPO.bazel", "WORKSPACE.bazel", "WORKSPACE"];
pub(super) const MANIFESTS: &[&str] = &[
    "MODULE.bazel",
    "REPO.bazel",
    "WORKSPACE.bazel",
    "WORKSPACE",
    "build.zig",
    "build.zig.zon",
];

pub(super) fn recognize(ctx: &Context<'_>, scope: &Path) -> crate::Result<Option<Match>> {
    let matched = match ctx.name {
        ".zig-cache" | "zig-cache" if ctx.parent.starts_with(scope) => {
            zig_cache(ctx)?.then(|| Match::build("zig build"))
        }
        "bazel-out" => {
            bazel_output(ctx, scope)?.then(|| Match::build("rerun the project's Bazel build"))
        }
        _ => None,
    };
    Ok(matched)
}

fn zig_cache(ctx: &Context<'_>) -> io::Result<bool> {
    // Both the global and the local cache have hash manifests and output buckets.
    // A project build runner is generated in the local cache. Builtin modules
    // and packages indicate a global cache mixed into that local cache.
    if !file(ctx.parent, "build.zig")
        || !directory(ctx.output, "h")
        || !directory(ctx.output, "o")
        || crate::present(&ctx.output.join("b"))?
        || crate::present(&ctx.output.join("p"))?
    {
        return Ok(false);
    }
    for entry in fs::read_dir(ctx.output.join("h"))? {
        let entry = entry?;
        let name = entry.file_name();
        if name
            .as_encoded_bytes()
            .strip_suffix(b".txt")
            .is_some_and(digest)
            && entry.file_type()?.is_file()
        {
            return zig_build_runner(&ctx.output.join("o"));
        }
    }
    Ok(false)
}

fn zig_build_runner(outputs: &Path) -> io::Result<bool> {
    let mut has_runner = false;
    for entry in fs::read_dir(outputs)? {
        let entry = entry?;
        if !digest(entry.file_name().as_encoded_bytes()) || !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path();
        // Older Zig releases also put compiled runtime libraries in the
        // global cache, but may not have a separate builtin-module directory.
        if any(&path, &["libcompiler_rt.a", "compiler_rt.lib"]) {
            return Ok(false);
        }
        has_runner = has_runner || any(&path, &["build", "build.exe"]);
    }
    Ok(has_runner)
}

fn digest(name: &[u8]) -> bool {
    name.len() == 32 && name.iter().all(u8::is_ascii_hexdigit)
}

fn bazel_output(ctx: &Context<'_>, scope: &Path) -> io::Result<bool> {
    let Some(execroot) = ctx.parent.parent().filter(|p| p.ends_with("execroot")) else {
        return Ok(false);
    };
    let Some(output_base) = execroot.parent().filter(|base| base.starts_with(scope)) else {
        return Ok(false);
    };
    if !file(ctx.output, "stable-status.txt") || !file(ctx.output, "volatile-status.txt") {
        return Ok(false);
    }
    let Some(workspace) = output_base
        .ancestors()
        .skip(1)
        .take_while(|path| path.starts_with(scope))
        .find(|path| any(path, BAZEL_MANIFESTS))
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
    crate::compression::open_source(&output_base.join(marker))?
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
    Ok(!crate::present(&daemon_state)?)
}
