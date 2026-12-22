//! Lean build output from Lake.
use super::{Context, Match, all, any, layout};

/// Matches Lake's default `.lake/build`, never the `.lake/packages` beside it.
///
/// Modules compile to `lib/lean` (`lib` before Lean 4.18) and `ir`.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == "build"
        && all(ctx.output, &["lib/", "ir/"])
        && layout(ctx.parent, &[".lake"]).is_some_and(|project| {
            project.starts_with(ctx.scope) && any(project, &["lakefile.lean", "lakefile.toml"])
        }))
    .then(|| Match::build("lake build"))
}
