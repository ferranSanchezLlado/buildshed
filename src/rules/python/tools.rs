//! Individual tox environments; a container or generic virtualenv is insufficient.
use crate::fs::read_regular;
use crate::rules::{Context, Match, file, layout};

/// Matches `.tox/NAME` when tox's own metadata names this environment.
pub(crate) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let project = layout(ctx.parent, &[".tox"])?;
    if !project.starts_with(ctx.scope)
        || !file(project, "tox.ini")
        || !file(ctx.output, "pyvenv.cfg")
    {
        return None;
    }
    let bytes = read_regular(&ctx.output.join(".tox-info.json"), 16 * 1024)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    (value["ToxEnv"]["name"].as_str() == Some(ctx.name)
        && value["ToxEnv"]["type"] == "VirtualEnvRunner"
        && value["Python"]["executable"].is_string())
    .then(|| Match::cache("rerun tox to recreate this environment"))
}
