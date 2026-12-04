//! Recognizes build output from Maven and Gradle projects.
use super::{Context, any, directory, file, layout, owner};
use std::path::{Component, Path, PathBuf};

/// Matches a Gradle build directory with generated compiler markers.
pub(super) fn gradle(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    Ok((ctx.name == "build"
        && (file(ctx.parent, "build.gradle") || file(ctx.parent, "build.gradle.kts"))
        && (directory(ctx.output, "intermediates")
            || directory(ctx.output, "generated/sources")
            || (directory(ctx.output, "classes/java/main")
                && file(ctx.output, "tmp/compileJava/previous-compilation-data.bin"))
            || (directory(ctx.output, "classes/kotlin/main")
                && file(
                    ctx.output,
                    "tmp/compileKotlin/previous-compilation-data.bin",
                ))))
    .then(|| super::Match::build("use the project's Gradle build task")))
}

/// Matches Gradle's `.gradle/buildOutputCleanup` cache in a settings-file project.
pub(super) fn gradle_cleanup(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    Ok((ctx.name == "buildOutputCleanup"
        && file(ctx.output, "cache.properties")
        && layout(ctx.parent, &[".gradle"]).is_some_and(|project| {
            project.starts_with(ctx.scope)
                && any(project, &["settings.gradle", "settings.gradle.kts"])
        }))
    .then(|| super::Match::build("rerun the Gradle build")))
}

/// Find the nearest Maven project in scope and recognize its configured output.
pub(super) fn maven(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    Ok(maven_output(ctx))
}

fn maven_output(ctx: &Context<'_>) -> Option<super::Match> {
    let (parent, output, scope) = (ctx.parent, ctx.output, ctx.scope);
    if !output.starts_with(scope) || !directory(output, "maven-status") {
        return None;
    }
    let project = owner(parent, scope, &["pom.xml"])?;
    let expected = project.join(maven_build_directory(project)?);
    (expected == output)
        .then(|| super::Match::build("use the project's Maven wrapper or mvn package"))
}

fn maven_build_directory(project: &Path) -> Option<PathBuf> {
    let path = project.join("pom.xml");
    let xml = crate::fs::read_regular(&path, 128 * 1024)?;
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
    let path = Path::new(raw);
    if raw.is_empty()
        || raw.contains('$')
        || path.is_absolute()
        || !path.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    Some(path.to_path_buf())
}
