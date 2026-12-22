//! Maven and Gradle build output.
use super::{Context, Match, all, any, directory, file, layout, owner, plain_relative};
use std::path::{Path, PathBuf};

/// Compiler state that Gradle keeps in its build directory; any one set will do.
///
/// The Kotlin plugin writes `previous-compilation-data.bin` before Kotlin 2.4.
/// Kotlin 2.4 keeps the classpath snapshot in its own directory, Kotlin 2.5
/// beside `last-build.bin`.
const GRADLE_STATE: &[&[&str]] = &[
    &["intermediates/"],
    &["generated/sources/"],
    &[
        "classes/java/main/",
        "tmp/compileJava/previous-compilation-data.bin",
    ],
    &[
        "classes/kotlin/main/",
        "tmp/compileKotlin/previous-compilation-data.bin",
    ],
    &[
        "classes/kotlin/main/",
        "kotlin/compileKotlin/cacheable/last-build.bin",
        "kotlin/compileKotlin/classpath-snapshot/shrunk-classpath-snapshot.bin",
    ],
    &[
        "classes/kotlin/main/",
        "kotlin/compileKotlin/cacheable/last-build.bin",
        "kotlin/compileKotlin/cacheable/shrunk-classpath-snapshot.bin",
    ],
];

/// Matches a Gradle build directory holding generated compiler state.
pub(super) fn gradle(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == "build"
        && any(ctx.parent, &["build.gradle", "build.gradle.kts"])
        && GRADLE_STATE.iter().any(|state| all(ctx.output, state)))
    .then(|| Match::build("use the project's Gradle build task"))
}

/// Matches an sbt meta-build's `project/target` beside `build.properties`,
/// under a project with `build.sbt`.
pub(super) fn sbt_meta_build(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == "target"
        && file(ctx.parent, "build.properties")
        && layout(ctx.parent, &["project"])
            .is_some_and(|root| root.starts_with(ctx.scope) && file(root, "build.sbt"))
        && all(ctx.output, &["config-classes/", "streams/"]))
    .then(|| Match::build("sbt compile"))
}

/// Matches Gradle's `.gradle/buildOutputCleanup` cache in a settings-file project.
pub(super) fn gradle_cleanup(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == "buildOutputCleanup"
        && file(ctx.output, "cache.properties")
        && layout(ctx.parent, &[".gradle"]).is_some_and(|project| {
            project.starts_with(ctx.scope)
                && any(project, &["settings.gradle", "settings.gradle.kts"])
        }))
    .then(|| Match::build("rerun the Gradle build"))
}

/// Matches the nearest in-scope Maven project's configured build directory.
pub(super) fn maven(ctx: &Context<'_>) -> Option<Match> {
    if !ctx.output.starts_with(ctx.scope) || !directory(ctx.output, "maven-status") {
        return None;
    }
    let project = owner(ctx.parent, ctx.scope, &["pom.xml"])?;
    let expected = project.join(maven_build_directory(project)?);
    (expected == ctx.output).then(|| Match::build("use the project's Maven wrapper or mvn package"))
}

/// Reads `project.build.directory` from `pom.xml`, defaulting to `target`.
/// Duplicates, interpolation and non-literal paths make it unknowable.
fn maven_build_directory(project: &Path) -> Option<PathBuf> {
    let xml = crate::fs::read_regular(&project.join("pom.xml"), 128 * 1024)?;
    let doc = roxmltree::Document::parse(std::str::from_utf8(&xml).ok()?).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "project"
        || !matches!(
            root.tag_name().namespace(),
            None | Some("http://maven.apache.org/POM/4.0.0")
        )
    {
        return None;
    }
    let mut node = root;
    for tag in ["build", "directory"] {
        let mut matches = node.children().filter(|n| {
            n.is_element()
                && n.tag_name().namespace() == root.tag_name().namespace()
                && n.tag_name().name() == tag
        });
        let Some(found) = matches.next() else {
            return Some("target".into());
        };
        if matches.next().is_some() {
            return None;
        }
        node = found;
    }
    if node.children().count() != 1 {
        return None;
    }
    let raw = node.text()?.trim();
    (!raw.contains('$') && plain_relative(Path::new(raw))).then(|| raw.into())
}
