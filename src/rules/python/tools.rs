//! Environments that tox and Snakemake name themselves, where a container or generic
//! virtualenv is insufficient, and the build
//! directories of PyInstaller and dbt, and what Cython, setuptools and coverage.py make.
use crate::{
    fs::{holds_only, read_regular},
    protection::Protection,
    rules::{Context, Match, all, any, begins_with, file, file::regular, marker, read_json},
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

/// Matches the `build` directory of setuptools: nothing but directories that it names after
/// the platform, and `lib` for a package without extension modules. An editable install in
/// strict mode is there, too, and in use.
pub(crate) fn setuptools(ctx: &Context<'_>) -> Option<Match> {
    let platform = |name: &str| {
        let kinds = ["lib.", "temp.", "bdist."];
        let rest = kinds.iter().find_map(|kind| name.strip_prefix(kind));
        let systems = ["linux-", "macosx-", "win-", "win32", "mingw_", "freebsd-"];
        rest.is_some_and(|rest| systems.iter().any(|system| rest.starts_with(system)))
    };
    (ctx.name == "build"
        && any(ctx.parent, &["setup.py", "pyproject.toml", "setup.cfg"])
        && holds_only(ctx.output, |name| name == "lib" || platform(name))
        && !holds_only(ctx.output, |name| !platform(name)))
    .then(|| Match::build("rebuild the package, such as with pip wheel --no-deps ."))
}

/// Matches coverage.py's report while the data that it was made from is beside it: those of
/// a later run are newer than the report. The tool writes `.gitignore` only into a
/// directory that was empty.
pub(crate) fn htmlcov(ctx: &Context<'_>) -> Option<Match> {
    let markers = [".gitignore=# Created by coverage.py", "status.json"];
    let written = |path: &Path| path.symlink_metadata().ok()?.modified().ok();
    let known = |name: &str| {
        let kinds = [".html", ".js", ".css", ".png"];
        matches!(name, ".gitignore" | "status.json") || kinds.iter().any(|end| name.ends_with(end))
    };
    (ctx.name == "htmlcov"
        && marker(ctx.parent, ".coverage=SQLite format 3")
        && all(ctx.output, &markers)
        && written(&ctx.parent.join(".coverage"))? <= written(&ctx.output.join("index.html"))?)
    .then(|| {
        let foreign = !holds_only(ctx.output, known);
        Match::build("coverage html").protected_if(foreign, Protection::UnexpectedEntry)
    })
}

/// Whether Cython wrote the C or C++ source `path`, from one beside it.
///
/// A released source archive, whose `PKG-INFO` marks it, has both, so that it builds
/// without Cython. In a Git repository, the ignore rules tell whether a clone has it.
pub(in crate::rules) fn cython(path: &Path) -> bool {
    let source = ["pyx", "py"]
        .iter()
        .any(|kind| regular(&path.with_extension(kind)));
    let signed = || begins_with(path, b"/* Generated by Cython ");
    source
        && signed()
        && path
            .ancestors()
            .skip(1)
            .take_while(|dir| !dir.ends_with("site-packages") && !dir.join("PKG-INFO").exists())
            .any(|dir| dir.join(".git").exists())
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
