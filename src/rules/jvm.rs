//! Recognizes build output from Maven, sbt, and Gradle projects.
use super::{Context, directory, file};

/// Common JVM project build-file markers.
pub(super) const MANIFESTS: &[&str] = &["pom.xml", "build.gradle", "build.gradle.kts", "build.sbt"];

/// Matches JVM build directories with tool-specific generated markers.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    let hint = match ctx.name {
        "target" if file(ctx.parent, "pom.xml") && directory(ctx.output, "maven-status") => {
            Some("use the project's Maven wrapper or mvn package")
        }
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
        };
        assert!(recognize(&ctx).unwrap().is_none());
    }
}
