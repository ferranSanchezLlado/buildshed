//! Recognizes Mix and rebar3 application output under `_build`.
use super::{Context, Match, file, layout};
use std::path::Path;

// Mix writes compiler manifests and the application's .app descriptor inside
// each app's own build subtree. Never match the shared `_build` root.
pub(super) fn mix(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    Ok(mix_app(ctx).then(|| Match::build("rerun mix compile")))
}

fn mix_app(ctx: &Context<'_>) -> bool {
    let Some(project) = layout(ctx.parent, &["_build", "*", "lib"]) else {
        return false;
    };
    let app = ctx.name;
    if !project.starts_with(ctx.scope)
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

pub(super) fn rebar(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    Ok((ctx.name == "ebin" && rebar_ebin(ctx)).then(|| Match::build("rebar3 compile")))
}

fn beam_file(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = crate::fs::open_regular(path) else {
        return false;
    };
    let mut header = [0; 12];
    file.read_exact(&mut header).is_ok() && &header[..4] == b"FOR1" && &header[8..] == b"BEAM"
}

/// Rebar can also store downloaded dependency sources under `_build`.
/// Only accept an ebin whose modules can all be rebuilt from this project's src/.
fn rebar_ebin(ctx: &Context<'_>) -> bool {
    let Some(owner) = layout(ctx.parent, &["_build", "*", "lib", "*"])
        .filter(|p| p.starts_with(ctx.scope) && file(p, "rebar.config"))
    else {
        return false;
    };
    let Some(name) = ctx.parent.file_name().and_then(|n| n.to_str()) else {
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
        assert!(mix(&ctx).unwrap().is_some());
        let elsewhere = project.join("elsewhere");
        ctx.scope = &elsewhere;
        assert!(mix(&ctx).unwrap().is_none());
        ctx.scope = project;
        fs::remove_file(output.join(".mix/compile.elixir")).unwrap();
        assert!(mix(&ctx).unwrap().is_none());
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
        assert!(mix(&ctx).unwrap().is_none());
    }
}
