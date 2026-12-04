//! Individual tox environments; a container or generic virtualenv is insufficient.
use crate::fs::read_regular;
use crate::rules::{Context, Match, file, layout};
use std::path::Path;

/// Matches `.tox/NAME` when tox's own metadata names this environment.
pub(crate) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let project = layout(ctx.parent, &[".tox"])?;
    if !project.starts_with(ctx.scope)
        || !configures_tox(project)
        || !file(ctx.output, "pyvenv.cfg")
    {
        return None;
    }
    let bytes = read_regular(&ctx.output.join(".tox-info.json"), 16 * 1024)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    // tox's virtualenv runner records its interpreter; tox-uv's runner does not.
    let runner = match value["ToxEnv"]["type"].as_str()? {
        "VirtualEnvRunner" => value["Python"]["executable"].is_string(),
        "UvVenvRunner" => true,
        _ => false,
    };
    (runner && value["ToxEnv"]["name"].as_str() == Some(ctx.name))
        .then(|| Match::cache("rerun tox to recreate this environment"))
}

/// tox reads `tox.ini`, `tox.toml`, or a `[tool.tox]` table in `pyproject.toml`.
fn configures_tox(project: &Path) -> bool {
    if file(project, "tox.ini") || file(project, "tox.toml") {
        return true;
    }
    let Some(bytes) = read_regular(&project.join("pyproject.toml"), 1024 * 1024) else {
        return false;
    };
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .is_some_and(|table| {
            table
                .get("tool")
                .and_then(|tool| tool.get("tox"))
                .is_some_and(toml::Value::is_table)
        })
}
