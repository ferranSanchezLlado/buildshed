//! Fixed on-disk signatures, plus Mix, rebar3 and Gradle outputs.
use super::{Context, Match, any, directory, file};

/// A fixed signature: the output name, any one manifest beside it, and every
/// marker inside it. A leading `*` in `output` matches a name suffix; a
/// trailing `/` on a marker requires a directory instead of a regular file.
pub(super) struct Entry {
    pub(super) output: &'static str,
    pub(super) manifests: &'static [&'static str],
    pub(super) markers: &'static [&'static str],
    pub(super) hint: &'static str,
    /// [`Match::build`] or [`Match::cache`].
    pub(super) kind: fn(&'static str) -> Match,
}

impl Entry {
    pub(super) fn recognize(&self, ctx: &Context<'_>) -> Option<Match> {
        let named = match self.output.strip_prefix('*') {
            Some(suffix) => ctx.name.ends_with(suffix),
            None => ctx.name == self.output,
        };
        (named
            && any(ctx.parent, self.manifests)
            && self
                .markers
                .iter()
                .all(|marker| match marker.strip_suffix('/') {
                    Some(dir) => directory(ctx.output, dir),
                    None => file(ctx.output, marker),
                }))
        .then(|| (self.kind)(self.hint))
    }
}

/// Matches Mix and rebar3 application output and Gradle's cleanup cache.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    if mix_app(ctx) {
        return Ok(Some(Match::build("rerun mix compile")));
    }
    if ctx.name == "ebin" && rebar_ebin(ctx) {
        return Ok(Some(Match::build("rebar3 compile")));
    }
    if ctx.name == "buildOutputCleanup"
        && ctx.parent.ends_with(".gradle")
        && file(ctx.output, "cache.properties")
        && let Some(project) = ctx.parent.parent()
        && project.starts_with(ctx.scope)
        && any(project, &["settings.gradle", "settings.gradle.kts"])
    {
        return Ok(Some(Match::build("rerun the Gradle build")));
    }
    Ok(None)
}

// Mix writes compiler manifests and the application's .app descriptor inside
// each app's own build subtree. Never match the shared `_build` root.
fn mix_app(ctx: &Context<'_>) -> bool {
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
        || !project.starts_with(ctx.scope)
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
    let Ok(mut file) = crate::file_io::open_regular(path) else {
        return false;
    };
    let mut header = [0; 12];
    file.read_exact(&mut header).is_ok() && &header[..4] == b"FOR1" && &header[8..] == b"BEAM"
}

/// Rebar can also store downloaded dependency sources under `_build`.
/// Only accept an ebin whose modules can all be rebuilt from this project's src/.
fn rebar_ebin(ctx: &Context<'_>) -> bool {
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
        .filter(|p| p.starts_with(ctx.scope) && file(p, "rebar.config"))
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
        let entries = crate::rules::RULES.iter().filter_map(|rule| match rule {
            crate::rules::Rule::Entry(entry) => Some(entry),
            _ => None,
        });
        for entry in entries {
            let tmp = tempfile::tempdir().unwrap();
            let parent = tmp.path();
            let name = entry.output.replace('*', "pkg");
            let output = parent.join(&name);
            let ctx = Context {
                parent,
                output: &output,
                name: &name,
                scope: parent,
            };
            for manifest in entry.manifests {
                assert!(entry.recognize(&ctx).is_none());
                fs::write(parent.join(manifest), "").unwrap();
            }
            for marker in entry.markers {
                assert!(entry.recognize(&ctx).is_none(), "{name} before {marker}");
                let path = output.join(marker.trim_end_matches('/'));
                if marker.ends_with('/') {
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(&path, "").unwrap();
                    assert!(entry.recognize(&ctx).is_none(), "{name} file {marker}");
                    fs::remove_file(&path).unwrap();
                    fs::create_dir_all(path).unwrap();
                } else {
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, "").unwrap();
                }
            }
            assert_eq!(entry.recognize(&ctx), Some((entry.kind)(entry.hint)));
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
        let mut ctx = Context {
            parent: output.parent().unwrap(),
            output: &output,
            name: "example",
            scope: project,
        };
        assert!(recognize(&ctx).unwrap().is_some());
        let elsewhere = project.join("elsewhere");
        ctx.scope = &elsewhere;
        assert!(recognize(&ctx).unwrap().is_none());
        ctx.scope = project;
        fs::remove_file(output.join(".mix/compile.elixir")).unwrap();
        assert!(recognize(&ctx).unwrap().is_none());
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
            scope: project,
        };
        assert!(recognize(&ctx).unwrap().is_none());
    }
}
