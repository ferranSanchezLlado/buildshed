//! Recognizes build output from Maven, sbt, and Gradle projects.
use super::{Context, directory, file};
use std::path::{Component, Path, PathBuf};

/// Common JVM project build-file markers.
pub(super) const MANIFESTS: &[&str] = &["pom.xml", "build.gradle", "build.gradle.kts", "build.sbt"];

/// Matches JVM build directories with tool-specific generated markers.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    let hint = match ctx.name {
        "target" if file(ctx.parent, "build.sbt") && directory(ctx.output, "streams") => {
            Some("sbt compile")
        }
        "build"
            if (file(ctx.parent, "build.gradle") || file(ctx.parent, "build.gradle.kts"))
                && (directory(ctx.output, "intermediates")
                    || directory(ctx.output, "generated/sources")
                    || (directory(ctx.output, "classes/java/main")
                        && file(ctx.output, "tmp/compileJava/previous-compilation-data.bin"))
                    || (directory(ctx.output, "classes/kotlin/main")
                        && file(
                            ctx.output,
                            "tmp/compileKotlin/previous-compilation-data.bin",
                        ))) =>
        {
            Some("use the project's Gradle build task")
        }
        _ => None,
    };
    Ok(hint.map(super::Match::build))
}

/// Find the nearest Maven project in scope and recognize its configured output.
pub(super) fn maven(ctx: &Context<'_>) -> Option<super::Match> {
    let (parent, output, scope) = (ctx.parent, ctx.output, ctx.scope);
    if !output.starts_with(scope) || !directory(output, "maven-status") {
        return None;
    }
    let project = parent
        .ancestors()
        .take_while(|p| p.starts_with(scope))
        .find(|p| file(p, "pom.xml"))?;
    let expected = project.join(maven_build_directory(project)?);
    (expected == output)
        .then(|| super::Match::build("use the project's Maven wrapper or mvn package"))
}

fn maven_build_directory(project: &Path) -> Option<PathBuf> {
    let path = project.join("pom.xml");
    let xml = crate::file_io::read_regular(&path, 128 * 1024)?;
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

#[cfg(test)]
mod tests {
    use super::recognize;
    use crate::rules::Context;
    use std::{fs, path::Path};
    use tempfile::tempdir;

    #[test]
    fn gradle_outputs_require_project_manifest_and_generated_marker() {
        let root = tempdir().unwrap();
        let project = root.path();
        let output = project.join("build");
        fs::create_dir_all(output.join("classes/java/main")).unwrap();
        fs::create_dir_all(output.join("tmp/compileJava")).unwrap();
        fs::write(
            output.join("tmp/compileJava/previous-compilation-data.bin"),
            "",
        )
        .unwrap();
        fs::write(project.join("build.gradle"), "").unwrap();
        let ctx = Context {
            parent: project,
            output: &output,
            name: "build",
            scope: project,
        };
        assert!(recognize(&ctx).unwrap().is_some());

        fs::remove_file(output.join("tmp/compileJava/previous-compilation-data.bin")).unwrap();
        assert!(recognize(&ctx).unwrap().is_none());
        fs::remove_dir_all(output.join("classes")).unwrap();
        assert!(recognize(&ctx).unwrap().is_none());
        let unrelated = Path::new("other");
        let ctx = Context {
            parent: unrelated,
            output: &output,
            name: "build",
            scope: unrelated,
        };
        assert!(recognize(&ctx).unwrap().is_none());
    }
}
