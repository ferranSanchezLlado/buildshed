//! Project-local caches with fixed on-disk signatures. Every marker is required.
use super::{Context, Match, any, file};

pub(super) const MANIFESTS: &[&str] = &[
    "meson.build",
    "dune-project",
    "settings.gradle",
    "settings.gradle.kts",
    "cabal.project",
    "stack.yaml",
    "mix.exs",
    "rebar.config",
    "deps.edn",
    "project.clj",
    "build.zig",
    "SConstruct",
    "build.xml",
    "wscript",
];

struct Entry {
    output: &'static str,
    manifests: &'static [&'static str],
    markers: &'static [&'static str],
    hint: &'static str,
}

const ENTRIES: &[Entry] = &[
    Entry {
        output: "build",
        manifests: &["meson.build"],
        markers: &["meson-private/coredata.dat", "build.ninja"],
        hint: "meson setup and compile",
    },
    Entry {
        output: "_build",
        manifests: &["dune-project"],
        markers: &[".db", ".digest-db"],
        hint: "dune build",
    },
    Entry {
        output: "dist-newstyle",
        manifests: &["cabal.project"],
        markers: &["cache/plan.json", "cache/compiler"],
        hint: "cabal build",
    },
];

pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    if ctx.name == "buildOutputCleanup"
        && ctx.parent.ends_with(".gradle")
        && file(ctx.output, "cache.properties")
        && ctx
            .parent
            .parent()
            .is_some_and(|p| any(p, &["settings.gradle", "settings.gradle.kts"]))
    {
        return Ok(Some(Match::build("rerun the Gradle build")));
    }
    Ok(ENTRIES
        .iter()
        .find(|e| {
            ctx.name == e.output
                && any(ctx.parent, e.manifests)
                && e.markers.iter().all(|m| file(ctx.output, m))
        })
        .map(|entry| Match::build(entry.hint)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn complete_signatures_required() {
        for entry in ENTRIES {
            let tmp = tempfile::tempdir().unwrap();
            let parent = tmp.path();
            let output = parent.join(entry.output);
            let ctx = Context {
                parent,
                output: &output,
                name: entry.output,
            };
            fs::write(parent.join(entry.manifests[0]), "").unwrap();
            for marker in entry.markers {
                assert!(recognize(&ctx).unwrap().is_none());
                let path = output.join(marker);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "").unwrap();
            }
            assert!(recognize(&ctx).unwrap().is_some());
        }
    }
}
