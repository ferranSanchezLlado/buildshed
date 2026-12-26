//! Environments that tox and Snakemake name themselves, where it is not enough that one
//! is a virtualenv or Conda's.
use crate::{
    fs::read_regular,
    protection::Protection,
    rules::{Context, Match, any, file, read_json},
};
use md5::{Digest, Md5};
use std::path::Path;

/// Matches `.tox/NAME` when tox's own metadata names this environment.
pub(crate) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&[".tox"])?;
    if !configures_tox(project) || !file(ctx.output, "pyvenv.cfg") {
        return None;
    }
    let value = read_json(&ctx.output.join(".tox-info.json"), 16 * 1024)?;
    // tox's virtualenvs, also `.pkg` to build the project, record their interpreter;
    // those of tox-uv do not.
    let runner = match value["ToxEnv"]["type"].as_str()? {
        "VirtualEnvRunner" | "Pep517VirtualEnvPackager" => {
            value["Python"]["executable"].is_string()
        }
        "UvVenvRunner" | "UvVenvPep517Packager" => true,
        _ => false,
    };
    (runner && value["ToxEnv"]["name"].as_str() == Some(ctx.name))
        .then(|| Match::cache("rerun tox to recreate this environment"))
}

/// tox reads `tox.ini`, `tox.toml`, or a `[tool.tox]` table in `pyproject.toml`.
fn configures_tox(project: &Path) -> bool {
    any(project, &["tox.ini", "tox.toml"])
        || super::pyproject(project).is_some_and(|table| {
            table
                .get("tool")
                .and_then(|tool| tool.get("tox"))
                .is_some_and(toml::Value::is_table)
        })
}

/// Matches `.snakemake/conda/HASH_`, which Snakemake installed from `HASH_.yaml`.
///
/// The hash is of where the environment is and what was asked for. It differs
/// if the tree has moved, when Snakemake no longer uses the environment, and
/// where a script or container adds to it.
pub(crate) fn snakemake(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&[".snakemake", "conda"])?;
    let hash = ctx.name.strip_suffix('_')?;
    let snakefiles = ["Snakefile", "workflow/Snakefile"];
    if !any(project, &snakefiles) || !file(ctx.output, super::CONDA_HISTORY) {
        return None;
    }
    let spec = read_regular(&ctx.output.with_extension("yaml"), 1024 * 1024)?;
    let requested = Md5::new()
        .chain_update(ctx.parent.to_str()?)
        .chain_update(spec)
        .finalize();
    (format!("{requested:x}") == hash).then(|| {
        Match::cache("snakemake --use-conda --conda-create-envs-only").protected_if(
            file(ctx.output, super::CONDA_STATE),
            Protection::UnexpectedEntry,
        )
    })
}
