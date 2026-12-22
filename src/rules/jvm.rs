//! Maven and Gradle build output.
use super::{
    Context, Match, all, any, directory, ends_with_ci, file, holds, layout, owner, plain_relative,
};
use crate::protection::Protection;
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
    .then(|| {
        let released = holds(&ctx.output.join("outputs"), is_android_release, 4);
        Match::build("use the project's Gradle build task")
            .protected_if(released, Protection::ReleaseBuild)
    })
}

/// Tests for what an Android build leaves of a release below `outputs/`: the
/// APK or app bundle that was shipped, or the `mapping.txt` and
/// `native-debug-symbols.zip` that read its crash reports. A new build produces
/// none of them again byte for byte.
///
/// The plugin names the directory after the variant, such as `apk/free/release`,
/// `bundle/freeDebug` or `mapping/release`; only debug variants are disposable.
fn is_android_release(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default();
    let variant = path.parent().and_then(Path::file_name).unwrap_or_default();
    // A build type may be called `nonDebug`.
    let debug = variant == "debug"
        || variant.to_str().is_some_and(|name| name.ends_with("Debug"))
            && !ends_with_ci(variant, "nondebug");
    (name == "mapping.txt"
        || name == "native-debug-symbols.zip"
        || ends_with_ci(name, ".apk")
        || ends_with_ci(name, ".aab"))
        && !debug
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn an_android_release_protects_the_gradle_build() {
        let project = tempfile::tempdir().unwrap();
        let output = project.path().join("build");
        fs::create_dir_all(output.join("intermediates")).unwrap();
        fs::write(project.path().join("build.gradle"), "").unwrap();
        for (path, expected) in [
            ("apk/debug/app-debug.apk", None),
            (
                "apk/androidTest/free/debug/app-free-debug-androidTest.apk",
                None,
            ),
            ("bundle/freeDebug/app-free-debug.aab", None),
            ("mapping/debug/mapping.txt", None),
            ("mapping/release/usage.txt", None),
            (
                "mapping/release/mapping.txt",
                Some(Protection::ReleaseBuild),
            ),
            (
                "mapping/free/release/mapping.txt",
                Some(Protection::ReleaseBuild),
            ),
            (
                "apk/free/release/app-free-release.apk",
                Some(Protection::ReleaseBuild),
            ),
            (
                "bundle/freeNonDebug/app-free-nonDebug.aab",
                Some(Protection::ReleaseBuild),
            ),
            (
                "native-debug-symbols/release/native-debug-symbols.zip",
                Some(Protection::ReleaseBuild),
            ),
            (
                "bundle/release/app-release.aab",
                Some(Protection::ReleaseBuild),
            ),
        ] {
            let path = output.join("outputs").join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "").unwrap();
            let found = crate::rules::recognize(&output, project.path())
                .unwrap()
                .unwrap();
            assert_eq!(found.rule.protection, expected, "{path:?}");
            fs::remove_dir_all(output.join("outputs")).unwrap();
        }
    }
}
