//! Mix and rebar3 application output under `_build`.
use super::{Context, Match, directory, file, layout};
use crate::protection::Protection;
use std::{io::Read, path::Path};

/// Matches one Mix app's build subtree, never the shared `_build` root.
///
/// Mix writes compiler manifests and the `.app` descriptor inside each app's subtree.
pub(super) fn mix(ctx: &Context<'_>) -> Option<Match> {
    let project = layout(ctx.parent, &["_build", "*", "lib"])?;
    let app = ctx.name;
    if !project.starts_with(ctx.scope)
        || !file(project, "mix.exs")
        || !file(ctx.output, ".mix/compile.elixir")
        || !file(ctx.output, &format!("ebin/{app}.app"))
    {
        return None;
    }
    let entries = std::fs::read_dir(ctx.output.join("ebin")).ok()?;
    entries
        .flatten()
        .any(|entry| {
            entry.file_name().to_string_lossy().ends_with(".beam") && beam_file(&entry.path())
        })
        .then(|| {
            let build = Match::build("rerun mix compile");
            // Mix links `priv` to the project's own. In a real directory the
            // running application may have stored uploads.
            if directory(ctx.output, "priv") {
                build.protected(Protection::UnexpectedEntry)
            } else {
                build
            }
        })
}

/// Matches a rebar3 `ebin` whose modules can all be rebuilt from this project's `src/`.
///
/// Rebar also keeps downloaded dependency sources under `_build`; those don't qualify.
pub(super) fn rebar(ctx: &Context<'_>) -> Option<Match> {
    if ctx.name != "ebin" {
        return None;
    }
    let owner = layout(ctx.parent, &["_build", "*", "lib", "*"])
        .filter(|p| p.starts_with(ctx.scope) && file(p, "rebar.config"))?;
    let name = ctx.parent.file_name()?.to_str()?;
    let descriptor = format!("{name}.app");
    if !file(owner, &format!("src/{descriptor}.src")) || !file(ctx.output, &descriptor) {
        return None;
    }
    let mut has_module = false;
    for entry in std::fs::read_dir(ctx.output).ok()? {
        let entry = entry.ok()?;
        let filename = entry.file_name();
        if filename == descriptor.as_str() {
            continue;
        }
        let module = filename.to_str()?.strip_suffix(".beam")?;
        if !file(owner, &format!("src/{module}.erl")) || !beam_file(&entry.path()) {
            return None;
        }
        has_module = true;
    }
    has_module.then(|| Match::build("rebar3 compile"))
}

/// Checks the IFF header of a regular BEAM file.
fn beam_file(path: &Path) -> bool {
    let Ok(mut file) = crate::fs::open_regular(path) else {
        return false;
    };
    let mut header = [0; 12];
    file.read_exact(&mut header).is_ok() && &header[..4] == b"FOR1" && &header[8..] == b"BEAM"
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
        assert_eq!(mix(&ctx).unwrap().protection, None);
        #[cfg(unix)]
        {
            fs::create_dir(project.join("priv")).unwrap();
            std::os::unix::fs::symlink("../../../../priv", output.join("priv")).unwrap();
            assert_eq!(mix(&ctx).unwrap().protection, None);
            fs::remove_file(output.join("priv")).unwrap();
        }
        fs::create_dir(output.join("priv")).unwrap();
        let kept = mix(&ctx).unwrap().protection;
        assert_eq!(kept, Some(Protection::UnexpectedEntry));
        let elsewhere = project.join("elsewhere");
        ctx.scope = &elsewhere;
        assert!(mix(&ctx).is_none());
        ctx.scope = project;
        fs::remove_file(output.join(".mix/compile.elixir")).unwrap();
        assert!(mix(&ctx).is_none());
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
        assert!(mix(&ctx).is_none());
    }
}
