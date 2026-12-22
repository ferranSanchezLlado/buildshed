//! Documentation that Sphinx built.
use super::{Context, Match, any, file::read_prefix};

/// Matches one output of Sphinx in `_build/` or `build/`, never that directory:
/// what running notebooks took hours to compute is kept there too.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let (marker, contents) = match ctx.name {
        "html" | "dirhtml" => (".buildinfo", "# Sphinx build info version 1"),
        // A pickled `sphinx.environment.BuildEnvironment`.
        "doctrees" => ("environment.pickle", "sphinx.environment"),
        _ => return None,
    };
    let project = ctx
        .project(&["_build"])
        .or_else(|| ctx.project(&["build"]))?;
    let notebooks = [".jupyter_cache/", "jupyter_execute/", "doctrees/nbsphinx/"];
    (any(project, &["conf.py", "source/conf.py"])
        && !any(ctx.parent, &notebooks)
        && read_prefix(&ctx.output.join(marker), 256)?
            .windows(contents.len())
            .any(|found| found == contents.as_bytes()))
    .then(|| Match::build("rerun the Sphinx build, such as make html"))
}
