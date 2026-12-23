//! Modules that the PureScript compiler writes to `output/`.
use super::{Context, Match, Protection, all, any, holds_only};

/// Matches the `output/` of a Spago project. Its name is so common that anything
/// at its top but the compiler's two files and compiled modules keeps it.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    if ctx.name != "output"
        || !any(ctx.parent, &["spago.yaml", "spago.dhall"])
        || !all(
            ctx.output,
            &["cache-db.json", r#"package.json={"type":"module"}"#],
        )
    {
        return None;
    }
    let compiled = |name: &str| {
        // Modules built into the compiler, such as `Prim`, have only documentation.
        matches!(name, "cache-db.json" | "package.json")
            || any(&ctx.output.join(name), &["externs.cbor", "docs.json"])
    };
    let foreign = !holds_only(ctx.output, compiled);
    Some(Match::cache("spago build").protected_if(foreign, Protection::UnexpectedEntry))
}
