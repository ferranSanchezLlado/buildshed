//! Mix and rebar3 application output under `_build`, and Hex packages in `deps`.
use super::{Context, Match, directory, file, hex, holds, read_text};
use crate::{fs::read_regular, protection::Protection};
use std::{io::Read, path::Path};

/// Matches one Mix app's build subtree, never the shared `_build` root.
///
/// Mix writes compiler manifests and the `.app` descriptor inside each app's subtree.
pub(super) fn mix(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&["_build", "*", "lib"])?;
    let app = ctx.name;
    if !file(project, "mix.exs")
        || !file(ctx.output, ".mix/compile.elixir")
        || !file(ctx.output, &format!("ebin/{app}.app"))
    {
        return None;
    }
    let module =
        |path: &Path| path.as_os_str().as_encoded_bytes().ends_with(b".beam") && beam_file(path);
    holds(&ctx.output.join("ebin"), module, 0).then(|| {
        // Mix links `priv` to the project's own. In a real directory the
        // running application may have stored uploads.
        Match::build("rerun mix compile")
            .protected_if(directory(ctx.output, "priv"), Protection::UnexpectedEntry)
    })
}

/// Matches an unpacked Hex package that `mix.lock` still names by checksum. Git
/// and path dependencies have no `.hex`.
pub(super) fn hex_package(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&["deps"])?;
    if !file(project, "mix.exs") || !file(ctx.output, ".hex") {
        return None;
    }
    // `"name": {:hex, :package, "version", "inner checksum", …`
    let lock = read_text(&project.join("mix.lock"), 1024 * 1024)?;
    let entry = format!("\"{}\": {{:hex, ", ctx.name);
    let locked = lock
        .lines()
        .find_map(|line| line.trim_start().strip_prefix(&entry))?;
    let checksum = locked.split('"').nth(3)?.as_bytes();
    let record = read_regular(&ctx.output.join(".hex"), 64 * 1024)?;
    if !hex(checksum, 64) || !record.windows(64).any(|part| part == checksum) {
        return None;
    }
    // `.hex` is written last, before Mix 1.17 `.fetch`. What is newer was edited
    // or compiled there; rebar3 has a directory of its own for that.
    let modified = |path: &Path| path.symlink_metadata()?.modified();
    let fetched = [".hex", ".fetch"].map(|name| modified(&ctx.output.join(name)).ok());
    let built = ctx.output.join("_build");
    let edited =
        |path: &Path| modified(path).ok() > fetched[0].max(fetched[1]) && !path.starts_with(&built);
    Some(Match::cache("mix deps.get").protected_if(
        holds(ctx.output, edited, u8::MAX),
        Protection::UnexpectedEntry,
    ))
}

/// Matches a rebar3 `ebin` whose modules can all be rebuilt from this project's `src/`.
///
/// Rebar also keeps downloaded dependency sources under `_build`; those don't qualify.
pub(super) fn rebar(ctx: &Context<'_>) -> Option<Match> {
    if ctx.name != "ebin" {
        return None;
    }
    let owner = ctx
        .project(&["_build", "*", "lib", "*"])
        .filter(|owner| file(owner, "rebar.config"))?;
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
