//! Project-local caches with fixed on-disk signatures. Every marker is required.
use super::{Context, Match, any, file};

pub(super) const MANIFESTS: &[&str] = &[
    "meson.build",
    "dune-project",
    "settings.gradle",
    "settings.gradle.kts",
    "cabal.project",
    "stack.yaml",
    "mix.exs",
    "rebar.config",
    "deps.edn",
    "project.clj",
    "build.zig",
    "SConstruct",
    "build.xml",
    "wscript",
];

struct Entry {
    output: &'static str,
    manifests: &'static [&'static str],
    markers: &'static [&'static str],
    hint: &'static str,
}

const ENTRIES: &[Entry] = &[
    Entry {
        output: "build",
        manifests: &["meson.build"],
        markers: &["meson-private/coredata.dat", "build.ninja"],
        hint: "meson setup and compile",
    },
    Entry {
        output: "_build",
        manifests: &["dune-project"],
        markers: &[".db", ".digest-db"],
        hint: "dune build",
    },
    Entry {
        output: "dist-newstyle",
        manifests: &["cabal.project"],
        markers: &["cache/plan.json", "cache/compiler"],
        hint: "cabal build",
    },
];

pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    Ok(ENTRIES
        .iter()
        .find(|e| {
            ctx.name == e.output
                && any(ctx.parent, e.manifests)
                && e.markers.iter().all(|m| file(ctx.output, m))
        })
        .map(|entry| Match::build(entry.hint)))
}

/// Gradle's `buildOutputCleanup` is only meaningful in a project whose
/// settings file is inside the active scan scope.
pub(super) fn recognize_scoped(
    ctx: &Context<'_>,
    scope: &std::path::Path,
) -> crate::Result<Option<Match>> {
    if mix_app(ctx, scope) {
        return Ok(Some(Match::build("rerun mix compile")));
    }
    if ctx.name == "ebin" && rebar_ebin(ctx, scope) {
        return Ok(Some(Match::build("rebar3 compile")));
    }
    if ctx.name == "buildOutputCleanup"
        && ctx.parent.ends_with(".gradle")
        && file(ctx.output, "cache.properties")
        && let Some(project) = ctx.parent.parent()
        && project.starts_with(scope)
        && any(project, &["settings.gradle", "settings.gradle.kts"])
    {
        return Ok(Some(Match::build("rerun the Gradle build")));
    }
    recognize(ctx)
}

// Mix writes compiler manifests and the application's .app descriptor inside
// each app's own build subtree. Never match the shared `_build` root.
fn mix_app(ctx: &Context<'_>, scope: &std::path::Path) -> bool {
    if !ctx.parent.ends_with("lib") {
        return false;
    }
    let Some(profile) = ctx.parent.parent() else {
        return false;
    };
    let Some(build) = profile.parent() else {
        return false;
    };
    let Some(project) = build.parent() else {
        return false;
    };
    let app = ctx.name;
    if build.file_name().is_none_or(|name| name != "_build")
        || !project.starts_with(scope)
        || !file(project, "mix.exs")
        || !file(ctx.output, ".mix/compile.elixir")
        || !file(ctx.output, &format!("ebin/{app}.app"))
    {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(ctx.output.join("ebin")) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        name.ends_with(".beam") && beam_file(&entry.path())
    })
}

fn beam_file(path: &std::path::Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = crate::compression::open_source(path) else {
        return false;
    };
    let mut header = [0; 12];
    file.read_exact(&mut header).is_ok() && &header[..4] == b"FOR1" && &header[8..] == b"BEAM"
}

/// Rebar can also store downloaded dependency sources under `_build`.
/// Only accept an ebin whose modules can all be rebuilt from this project's src/.
fn rebar_ebin(ctx: &Context<'_>, scope: &std::path::Path) -> bool {
    let app = ctx.parent;
    let Some(lib) = app.parent().filter(|p| p.ends_with("lib")) else {
        return false;
    };
    let Some(build) = lib
        .parent()
        .and_then(|p| p.parent())
        .filter(|p| p.ends_with("_build"))
    else {
        return false;
    };
    let Some(owner) = build
        .parent()
        .filter(|p| p.starts_with(scope) && file(p, "rebar.config"))
    else {
        return false;
    };
    let Some(name) = app.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let descriptor = format!("{name}.app");
    if !file(owner, &format!("src/{descriptor}.src")) || !file(ctx.output, &descriptor) {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(ctx.output) else {
        return false;
    };
    let mut has_module = false;
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let filename = entry.file_name();
        if filename == descriptor.as_str() {
            continue;
        }
        let Some(module) = filename.to_str().and_then(|s| s.strip_suffix(".beam")) else {
            return false;
        };
        if !file(owner, &format!("src/{module}.erl")) || !beam_file(&entry.path()) {
            return false;
        }
        has_module = true;
    }
    has_module
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn complete_signatures_required() {
        for entry in ENTRIES {
            let tmp = tempfile::tempdir().unwrap();
            let parent = tmp.path();
            let output = parent.join(entry.output);
            let ctx = Context {
                parent,
                output: &output,
                name: entry.output,
            };
            fs::write(parent.join(entry.manifests[0]), "").unwrap();
            for marker in entry.markers {
                assert!(recognize(&ctx).unwrap().is_none());
                let path = output.join(marker);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "").unwrap();
            }
            assert!(recognize(&ctx).unwrap().is_some());
        }
    }

    #[test]
    fn mix_recognizes_only_scoped_app_output_with_complete_markers() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path();
        fs::write(project.join("mix.exs"), "").unwrap();
        let output = project.join("_build/dev/lib/example");
        fs::create_dir_all(output.join(".mix")).unwrap();
        fs::create_dir_all(output.join("ebin")).unwrap();
        fs::write(output.join(".mix/compile.elixir"), "").unwrap();
        fs::write(output.join("ebin/example.app"), "").unwrap();
        fs::write(output.join("ebin/Elixir.Example.beam"), b"FOR1\0\0\0\0BEAM").unwrap();
        let ctx = Context {
            parent: output.parent().unwrap(),
            output: &output,
            name: "example",
        };
        assert!(recognize_scoped(&ctx, project).unwrap().is_some());
        assert!(
            recognize_scoped(&ctx, &project.join("elsewhere"))
                .unwrap()
                .is_none()
        );
        fs::remove_file(output.join(".mix/compile.elixir")).unwrap();
        assert!(recognize_scoped(&ctx, project).unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn mix_rejects_symlinked_signature_evidence() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let project = root.path();
        fs::write(project.join("mix.exs"), "").unwrap();
        let output = project.join("_build/dev/lib/example");
        fs::create_dir_all(output.join(".mix")).unwrap();
        fs::create_dir_all(output.join("ebin")).unwrap();
        fs::write(project.join("manifest"), "").unwrap();
        symlink(project.join("manifest"), output.join(".mix/compile.elixir")).unwrap();
        fs::write(output.join("ebin/example.app"), "").unwrap();
        fs::write(output.join("ebin/example.beam"), "").unwrap();
        let ctx = Context {
            parent: output.parent().unwrap(),
            output: &output,
            name: "example",
        };
        assert!(recognize_scoped(&ctx, project).unwrap().is_none());
    }
}
