//! Environments that Pixi installs for a workspace.
use super::{Context, Match, file, python::CONDA_STATE, read_json};
use crate::protection::Protection;
use std::path::Path;

/// Matches one `.pixi/envs/<name>`, never the `.pixi/config.toml` beside `envs`.
///
/// Pixi records the environment's name and manifest in `conda-meta/pixi`. Both
/// must agree with where it is: `~/.pixi/envs` holds global tools instead.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx
        .project(&[".pixi", "envs"])
        .filter(|project| file(project, "pixi.lock"))?;
    let state = "conda-meta/pixi";
    if !file(ctx.output, state) {
        return None;
    }
    let json = read_json(&ctx.output.join(state), 256 * 1024)?;
    let recorded = |key| json.get(key)?.as_str();
    let manifest = Path::new(recorded("manifest_path")?);
    (recorded("environment_name")? == ctx.name
        && manifest.parent() == Some(project)
        && file(project, manifest.file_name()?.to_str()?))
    .then(|| {
        Match::cache("pixi install --frozen --environment <name>")
            .protected_if(file(ctx.output, CONDA_STATE), Protection::UnexpectedEntry)
    })
}

#[cfg(test)]
mod tests {
    use super::Match;
    use std::{fs, path::Path};

    #[test]
    fn environments_must_record_their_name_and_an_in_scope_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let output = project.join(".pixi/envs/lint");
        let state = output.join("conda-meta/pixi");
        fs::create_dir_all(state.parent().unwrap()).unwrap();
        let record = |manifest: &Path, name| {
            let json = serde_json::json!({"manifest_path": manifest, "environment_name": name});
            fs::write(&state, json.to_string()).unwrap();
        };
        let found = |scope: &Path| {
            let found = crate::rules::recognize(&output, scope).unwrap();
            found.map(|found| found.rule)
        };
        let manifest = project.join("pyproject.toml");
        record(&manifest, "lint");
        fs::write(&manifest, "").unwrap();
        assert_eq!(found(&project), None);
        fs::write(project.join("pixi.lock"), "").unwrap();
        let expected = Some(Match::cache("pixi install --frozen --environment <name>"));
        assert_eq!(found(&project), expected);
        let variables = output.join("conda-meta/state");
        fs::write(&variables, "{}").unwrap();
        assert!(found(&project).unwrap().protection.is_some());
        fs::remove_file(variables).unwrap();
        assert_eq!(found(&project.join(".pixi")), None);

        record(&manifest, "default");
        assert_eq!(found(&project), None);
        let elsewhere = tmp.path().join("pyproject.toml");
        fs::write(&elsewhere, "").unwrap();
        record(&elsewhere, "lint");
        assert_eq!(found(&project), None);
        record(&project.join("pixi.toml"), "lint");
        assert_eq!(found(&project), None);
    }
}
