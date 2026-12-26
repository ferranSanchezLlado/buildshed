//! Environments that tox and Snakemake name themselves, where a container or generic
//! virtualenv is insufficient, and the build
//! directories of PyInstaller and dbt.
use crate::{
    fs::{holds_only, read_regular},
    protection::Protection,
    rules::{Context, Match, all, any, file, marker, read_json},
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

/// Matches PyInstaller's `build/NAME`, for the `NAME.spec` beside `build`: its report on
/// that program's modules, which it writes last, names it too. The program is in `dist`.
pub(crate) fn pyinstaller(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&["build"])?;
    let name = ctx.name;
    let markers = [
        &format!("warn-{name}.txt=\nThis file lists modules PyInstaller was not able to find."),
        &format!("xref-{name}.html"),
        "Analysis-00.toc",
    ];
    (file(project, &format!("{name}.spec")) && all(ctx.output, &markers))
        .then(|| Match::build("rerun PyInstaller with the .spec file"))
}

/// What dbt writes into `target`, apart from the statements in two directories.
const DBT: &[&str] = &[
    "compiled",
    "run",
    "catalog.json",
    "graph.gpickle",
    "graph_summary.json",
    "index.html",
    "manifest.json",
    "osi_document.json",
    "partial_parse.msgpack",
    "partial_parse.pickle",
    "perf_info.json",
    "run_results.json",
    "semantic_manifest.json",
    "sources.json",
    "static_index.html",
];

/// Matches the `target` of a dbt project. Tutorials put a DuckDB database there too.
pub(crate) fn dbt(ctx: &Context<'_>) -> Option<Match> {
    let schema =
        r#"manifest.json={"metadata": {"dbt_schema_version": "https://schemas.getdbt.com/"#;
    (ctx.name == "target" && file(ctx.parent, "dbt_project.yml") && marker(ctx.output, schema))
        .then(|| {
            let known = holds_only(ctx.output, |name| DBT.contains(&name));
            Match::build("rerun dbt").protected_if(!known, Protection::UnexpectedEntry)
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
