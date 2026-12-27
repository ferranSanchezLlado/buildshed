//! Build output of Maven, Gradle and sbt.
use super::{
    Context, Match, all, any, directory, ends_with_ci, file, holds, installer, owner,
    plain_relative, read_text,
};
use crate::protection::Protection;
use roxmltree::Node;
use std::path::{Path, PathBuf};

const POM_LIMIT: u64 = 128 * 1024;
pub(super) const GRADLE_SETTINGS: &[&str] = &["settings.gradle", "settings.gradle.kts"];

/// Compiler state that Gradle keeps in its build directory; any one set will do.
/// The Kotlin plugin writes `previous-compilation-data.bin` before Kotlin 2.4.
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
];

/// What development servers and fuzzers keep in the build directory between runs.
const DATA: &[&str] = &[
    // The databases of JHipster and of Ktor's tutorial.
    "h2db/db/*.mv.db",
    "*.mv.db",
    // The local Datastore of App Engine, in the unpacked application.
    "*/WEB-INF/appengine-generated/local_db.bin",
    // A test network of Corda.
    "nodes/*/persistence.mv.db",
    // Lagom's Cassandra.
    "embedded-cassandra/",
    // The inputs that JQF found.
    "fuzz-results/",
];

/// Tests for the state of a Kotlin 2.4 or later compiler task in `output`:
/// `compileKotlin`, or `compileKotlinJvm` and the like in a multiplatform project.
/// Kotlin 2.4 keeps the classpath snapshot in its own directory, Kotlin 2.5
/// beside `last-build.bin`.
fn kotlin_state(output: &Path) -> bool {
    const SNAPSHOTS: &[&str] = &[
        "classpath-snapshot/shrunk-classpath-snapshot.bin",
        "cacheable/shrunk-classpath-snapshot.bin",
    ];
    all(output, &["classes/kotlin/", "kotlin/"])
        && std::fs::read_dir(output.join("kotlin")).is_ok_and(|tasks| {
            tasks.flatten().any(|task| {
                let name = task.file_name();
                name.as_encoded_bytes().starts_with(b"compileKotlin")
                    && file(&task.path(), "cacheable/last-build.bin")
                    && any(&task.path(), SNAPSHOTS)
            })
        })
}

/// Matches a Gradle build directory holding generated compiler state. Settings
/// may give a build file any name, often that of the project.
pub(super) fn gradle(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == "build"
        && (GRADLE_STATE.iter().any(|state| all(ctx.output, state)) || kotlin_state(ctx.output))
        && (any(ctx.parent, &["build.gradle", "build.gradle.kts"])
            || any(ctx.parent, &["*.gradle", "*.gradle.kts"])
                && owner(ctx.parent, ctx.scope, GRADLE_SETTINGS).is_some()))
    .then(|| {
        // Kotlin/Native links into `bin/iosArm64/releaseFramework`, or `fooReleaseFramework`
        // for a binary with a name.
        let symbols = |path: &Path| {
            lies_in(path, ctx.output, |dir| dir.contains("release"))
                && lies_in(path, ctx.output, |dir| dir.ends_with(".dsym"))
        };
        // Of Compose, in `main/dmg/` or the like, and of the plugins that run jpackage.
        let released = holds(&ctx.output.join("outputs"), is_android_release, 4)
            || holds(&ctx.output.join("bin"), symbols, 4)
            || holds(&ctx.output.join("compose/binaries"), installer, 2)
            || holds(&ctx.output.join("jpackage"), installer, 0);
        Match::build("use the project's Gradle build task")
            .protected_if(released, Protection::ReleaseBuild)
            .protected_if(any(ctx.output, DATA), Protection::LocalData)
    })
}

/// Tests for what an Android build leaves of a release below `outputs/`: the
/// APK or app bundle that was shipped, or the `mapping.txt` and
/// `native-debug-symbols.zip` that read its crash reports. A new build produces
/// none of them again byte for byte.
///
/// The plugin names the directory after the variant, such as `apk/free/release`,
/// `bundle/freeDebug` or `mapping/release`; only debug variants are disposable.
/// Flutter copies every APK to `flutter-apk`, where its own name ends in the variant.
pub(super) fn is_android_release(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default();
    let variant = path.parent().and_then(Path::file_name).unwrap_or_default();
    // A build type may be called `nonDebug`.
    let debug = variant == "debug"
        || variant.to_str().is_some_and(|name| name.ends_with("Debug"))
            && !ends_with_ci(variant, "nondebug")
        || variant == "flutter-apk" && ends_with_ci(name, "-debug.apk");
    (name == "mapping.txt"
        || name == "native-debug-symbols.zip"
        || ends_with_ci(name, ".apk")
        || ends_with_ci(name, ".aab"))
        && !debug
}

/// Tests the names of the directories from `output` to `path`, in lower case.
pub(super) fn lies_in(path: &Path, output: &Path, named: impl Fn(&str) -> bool) -> bool {
    let dirs = path.parent().and_then(|dir| dir.strip_prefix(output).ok());
    dirs.is_some_and(|dirs| {
        dirs.iter()
            .any(|dir| named(&dir.to_string_lossy().to_ascii_lowercase()))
    })
}

/// Matches the `target` of a project with a `build.sbt`.
pub(super) fn sbt(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == "target" && file(ctx.parent, "build.sbt") && directory(ctx.output, "streams"))
        .then(|| {
            Match::build("sbt compile").protected_if(any(ctx.output, DATA), Protection::LocalData)
        })
}

/// Matches an sbt meta-build's `project/target` beside `build.properties`,
/// under a project with `build.sbt`.
pub(super) fn sbt_meta_build(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == "target"
        && file(ctx.parent, "build.properties")
        && ctx
            .project(&["project"])
            .is_some_and(|root| file(root, "build.sbt"))
        && all(ctx.output, &["config-classes/", "streams/"]))
    .then(|| Match::build("sbt compile"))
}

/// Matches the `target` of an sbt subproject, which only the build above it
/// describes, by the record of its incremental compiler.
pub(super) fn sbt_subproject(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == "target"
        && all(ctx.output, &["streams/", "*/zinc/*.zip"])
        && owner(ctx.parent, ctx.scope, &["project/build.properties"])
            .is_some_and(|root| file(root, "build.sbt")))
    .then(|| Match::build("sbt compile"))
}

/// Matches the nearest in-scope Maven project's configured build directory.
pub(super) fn maven(ctx: &Context<'_>) -> Option<Match> {
    if !ctx.output.starts_with(ctx.scope) {
        return None;
    }
    // Builds without incremental compilation leave no `maven-status/`, but the
    // record of a jar.
    let jar = if directory(ctx.output, "maven-status") {
        None
    } else {
        let jar = ctx.output.join("maven-archiver/pom.properties");
        Some(read_text(&jar, POM_LIMIT)?)
    };
    let project = owner(ctx.parent, ctx.scope, &["pom.xml"])?;
    let (artifact, directory) = pom(project)?;
    let packaged = |jar: String| {
        let name = jar.lines().find_map(|l| l.strip_prefix("artifactId="));
        name.is_some() && name == artifact.as_deref()
    };
    (project.join(directory) == ctx.output && jar.is_none_or(packaged)).then(|| {
        Match::build("use the project's Maven wrapper or mvn package")
            .protected_if(any(ctx.output, DATA), Protection::LocalData)
    })
}

/// Reads the project's own `artifactId` and `build.directory` from `pom.xml`, the
/// latter defaulting to `target`. Duplicates, interpolation and non-literal paths
/// make it unknowable.
fn pom(project: &Path) -> Option<(Option<String>, PathBuf)> {
    let xml = read_text(&project.join("pom.xml"), POM_LIMIT)?;
    let doc = roxmltree::Document::parse(&xml).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "project"
        || !matches!(
            root.tag_name().namespace(),
            None | Some("http://maven.apache.org/POM/4.0.0")
        )
    {
        return None;
    }
    let artifact = children(root, "artifactId").next().and_then(|n| n.text());
    let artifact = artifact.map(|name| name.trim().to_owned());
    let mut node = root;
    for tag in ["build", "directory"] {
        let mut matches = children(node, tag);
        let Some(found) = matches.next() else {
            return Some((artifact, "target".into()));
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
    (!raw.contains('$') && plain_relative(Path::new(raw))).then(|| (artifact, raw.into()))
}

/// The elements `tag` right inside `node`.
fn children<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |n| {
        n.is_element()
            && n.tag_name().namespace() == node.tag_name().namespace()
            && n.tag_name().name() == tag
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::tests::{matched, write};
    use std::fs;

    #[test]
    fn databases_and_found_inputs_protect_every_jvm_build() {
        for (output, files) in [
            ("target", ["pom.xml=<project/>", "target/maven-status/a"]),
            ("target", ["build.sbt=", "target/streams/a"]),
            ("build", ["build.gradle=", "build/intermediates/a"]),
        ] {
            let project = tempfile::tempdir().unwrap();
            let output = project.path().join(output);
            for file in files {
                let (path, text) = file.split_once('=').unwrap_or((file, ""));
                write(&project.path().join(path), text);
            }
            for (path, kept) in [
                ("h2db/testdb/shop.mv.db", false),
                ("h2db/db/shop.mv.db", true),
                ("db.mv.db", true),
                ("shop-1.0/WEB-INF/appengine-generated/local_db.bin", true),
                ("nodes/PartyA/persistence.mv.db", true),
                ("embedded-cassandra/data/a", true),
                ("fuzz-results/ShopTest/order/failures/id_000000", true),
            ] {
                write(&output.join(path), "");
                let found = matched(&output, project.path()).unwrap().protection;
                assert_eq!(found, kept.then_some(Protection::LocalData), "{path}");
                fs::remove_dir_all(output.join(path.split('/').next().unwrap()))
                    .or_else(|_| fs::remove_file(output.join(path)))
                    .unwrap();
            }
        }
    }

    #[test]
    fn an_android_release_protects_the_gradle_build() {
        let project = tempfile::tempdir().unwrap();
        let output = project.path().join("build");
        fs::create_dir_all(output.join("intermediates")).unwrap();
        fs::write(project.path().join("build.gradle"), "").unwrap();
        for (path, released) in [
            (
                "../bin/iosArm64/debugFramework/App.framework.dSYM/Contents/Info.plist",
                false,
            ),
            (
                "../bin/iosArm64/releaseFramework/App.framework.dSYM/Contents/Info.plist",
                true,
            ),
            (
                "../bin/iosArm64/fooReleaseFramework/App.framework.dSYM/Contents/Info.plist",
                true,
            ),
            ("../bin/linuxX64/releaseExecutable/app.kexe", false),
            ("apk/debug/app-debug.apk", false),
            (
                "apk/androidTest/free/debug/app-free-debug-androidTest.apk",
                false,
            ),
            ("bundle/freeDebug/app-free-debug.aab", false),
            ("mapping/debug/mapping.txt", false),
            ("mapping/release/usage.txt", false),
            ("mapping/release/mapping.txt", true),
            ("mapping/free/release/mapping.txt", true),
            ("apk/free/release/app-free-release.apk", true),
            ("bundle/freeNonDebug/app-free-nonDebug.aab", true),
            (
                "native-debug-symbols/release/native-debug-symbols.zip",
                true,
            ),
            ("bundle/release/app-release.aab", true),
            ("../compose/binaries/main/app/App/App.exe", false),
            ("../compose/binaries/main-release/dmg/App-1.0.dmg", true),
            ("../jpackage/App-1.0.msi", true),
        ] {
            let path = output.join("outputs").join(path);
            write(&path, "");
            let found = matched(&output, project.path()).unwrap();
            let expected = released.then_some(Protection::ReleaseBuild);
            assert_eq!(found.protection, expected, "{path:?}");
            fs::remove_file(&path).unwrap();
        }
    }
}
