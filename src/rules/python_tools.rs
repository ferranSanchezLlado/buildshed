//! Recognize individual tox environments; a container or generic virtualenv is insufficient.
use super::{Context, Match, file};
use crate::file_io::read_regular;

pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    Ok(tox_env(ctx))
}

fn tox_env(ctx: &Context<'_>) -> Option<Match> {
    if ctx.parent.file_name().is_none_or(|name| name != ".tox") {
        return None;
    }
    let project = ctx.parent.parent()?;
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
