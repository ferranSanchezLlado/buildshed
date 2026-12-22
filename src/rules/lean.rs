//! Lean build output from Lake.
use super::{Context, Match, all, ancestors_in_scope, any, read_text};
use std::path::Path;

/// Matches Lake's default `.lake/build`, never the `.lake/packages` beside it.
///
/// Modules compile to `lib/lean` (`lib` before Lean 4.18) and `ir`.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&[".lake"])?;
    (ctx.name == "build"
        && all(ctx.output, &["lib/", "ir/"])
        && any(project, &["lakefile.lean", "lakefile.toml"]))
    .then(|| {
        // A dependency is rebuilt from the project whose `.lake/packages` holds it.
        let hint = if ancestors_in_scope(project, ctx.scope).any(uses_mathlib) {
            "lake exe cache get, then lake build (hours without Mathlib's cache)"
        } else {
            "lake build"
        };
        Match::build(hint)
    })
}

/// Whether the Lake manifest in `project` names Mathlib, as a dependency or as
/// the project itself.
fn uses_mathlib(project: &Path) -> bool {
    read_text(&project.join("lake-manifest.json"), 1024 * 1024)
        .is_some_and(|manifest| manifest.contains("\"mathlib\""))
}
