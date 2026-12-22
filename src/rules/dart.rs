//! Dart and Flutter package state, Flutter and build-runner output, and test caches.
use super::{
    Context, Match, any, directory, ends_with_ci, file, holds, jvm::is_android_release, layout,
    lower_hex,
};
use crate::{fs::read_regular, protection::Protection};
use std::{ffi::OsStr, path::Path};

pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let (parent, output) = (ctx.parent, ctx.output);
    match ctx.name {
        // A member of a workspace has a reference to it instead.
        ".dart_tool"
            if file(parent, "pubspec.yaml")
                && any(output, &["package_config.json", "pub/workspace_ref.json"]) =>
        {
            // sqflite's default databases and the browser profile of `flutter run`.
            let data = any(output, &["sqflite_common_ffi/", "chrome-device/"]);
            Some(
                Match::cache("dart pub get or flutter pub get; rerun project generators")
                    .protected_if(data, Protection::UnexpectedEntry),
            )
        }
        "build"
            if layout(parent, &[".dart_tool"])
                .is_some_and(|project| file(project, "pubspec.yaml"))
                && file(output, "asset_graph.json")
                && file(output, "entrypoint/build.dart") =>
        {
            Some(Match::build("dart run build_runner build"))
        }
        "build" if file(parent, "pubspec.yaml") && holds(output, is_build_id, 4) => {
            let released = holds(output, |path| is_release(path, output), u8::MAX);
            // With what `.dart_tool` remembers of it, a desktop build would fail.
            Some(
                Match::build("flutter clean, then the project's flutter build or run command")
                    .protected_if(released, Protection::ReleaseBuild),
            )
        }
        "test_cache"
            if layout(parent, &["build"]).is_some_and(|project| {
                file(project, "pubspec.yaml") && file(project, ".dart_tool/package_config.json")
            }) && flutter_test_kernel(output) =>
        {
            Some(Match::build("flutter test"))
        }
        _ => None,
    }
}

/// Tests for the `.last_build_id` that Flutter leaves in the directory it
/// assembles into, such as `build/web` or `build/app/intermediates/flutter/debug`.
fn is_build_id(path: &Path) -> bool {
    path.file_name() == Some(OsStr::new(".last_build_id"))
        && read_regular(path, 32).is_some_and(|id| lower_hex(&id, 32))
}

/// Tests for what a release leaves in `output`: anything built for an Android,
/// Apple or desktop release, an archive for a store, and the symbols that read
/// crash reports. A release for the web leaves nothing of the kind.
fn is_release(path: &Path, output: &Path) -> bool {
    let dirs = path.parent().and_then(|dir| dir.strip_prefix(output).ok());
    let named = |name: &OsStr| {
        let name = name.to_string_lossy().to_ascii_lowercase();
        name.starts_with("release")
            || [".xcarchive", ".dsym", "release"]
                .iter()
                .any(|end| name.ends_with(end))
    };
    // Every web build comes with the symbols of its engine, `canvaskit.js.symbols`.
    let file = path.file_name().unwrap_or_default();
    is_android_release(path)
        || ends_with_ci(file, ".ipa")
        || ends_with_ci(file, ".symbols") && !ends_with_ci(file, ".js.symbols")
        || dirs.is_some_and(|dirs| dirs.iter().any(named))
}

/// Checks for a Flutter test kernel cache file in the expected build subdirectory.
fn flutter_test_kernel(output: &Path) -> bool {
    let kernel = |path: &Path| {
        let name = path.file_name().and_then(OsStr::to_str);
        name.and_then(|name| name.split_once('.'))
            .is_some_and(|(digest, suffix)| {
                lower_hex(digest.as_bytes(), 32)
                    && matches!(suffix, "cache.dill" | "cache.dill.track.dill")
            })
    };
    directory(output, "build") && holds(&output.join("build"), kernel, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_flutter_build_goes_unless_it_holds_a_release() {
        let project = tempfile::tempdir().unwrap();
        let output = project.path().join("build");
        let write = |path: &Path, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let recognize = || super::super::recognize(&output, project.path()).unwrap();
        write(&project.path().join("pubspec.yaml"), "name: example\n");
        let id = output.join("app/intermediates/flutter/debug/.last_build_id");
        write(&id, "last");
        assert_eq!(recognize(), None);
        write(&id, "057f2cb824822d806818f0aa5e787fab");
        for (path, released) in [
            ("web/canvaskit/canvaskit.js.symbols", false),
            ("app/outputs/flutter-apk/app-debug.apk", false),
            ("ios/Debug-iphonesimulator/Runner.app/Runner", false),
            ("app/outputs/flutter-apk/app-staging.apk", true),
            ("symbols/app.android-arm64.symbols", true),
            ("ios/ipa/example.ipa", true),
            ("ios/archive/Runner.xcarchive/Info.plist", true),
            ("ios/Release-iphoneos/Runner.app/Runner", true),
            ("macos/App.app.dSYM/Contents/Info.plist", true),
            ("linux/x64/release/bundle/example", true),
        ] {
            write(&output.join(path), "");
            let expected = released.then_some(Protection::ReleaseBuild);
            assert_eq!(recognize().unwrap().rule.protection, expected, "{path}");
            fs::remove_file(output.join(path)).unwrap();
        }
    }

    #[test]
    fn application_data_protects_dart_tool() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let output = root.join(".dart_tool");
        fs::create_dir(&output).unwrap();
        fs::write(root.join("pubspec.yaml"), "name: example\n").unwrap();
        fs::write(output.join("package_config.json"), "{}").unwrap();
        let protection = || {
            let found = super::super::recognize(&output, root).unwrap().unwrap();
            found.rule.protection
        };
        assert_eq!(protection(), None);
        fs::create_dir_all(output.join("sqflite_common_ffi/databases")).unwrap();
        assert_eq!(protection(), Some(Protection::UnexpectedEntry));
    }

    #[test]
    fn build_runner_requires_both_markers_inside_dart_tool() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let parent = root.join(".dart_tool");
        let output = parent.join("build");
        fs::create_dir_all(output.join("entrypoint")).unwrap();
        fs::write(root.join("pubspec.yaml"), "name: example\n").unwrap();
        fs::write(output.join("asset_graph.json"), "{}").unwrap();
        assert_eq!(super::super::recognize(&output, &parent).unwrap(), None);
        fs::write(output.join("entrypoint/build.dart"), "").unwrap();
        assert_eq!(
            super::super::recognize(&output, &parent)
                .unwrap()
                .map(|found| found.rule),
            Some(Match::build("dart run build_runner build"))
        );
        let moved = root.join("build");
        fs::rename(&output, &moved).unwrap();
        assert_eq!(super::super::recognize(&moved, root).unwrap(), None);
    }

    #[test]
    fn flutter_matches_the_test_kernel_cache_and_leaves_other_build_output_alone() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let parent = root.join("build");
        let output = parent.join("test_cache");
        fs::create_dir_all(output.join("build")).unwrap();
        fs::create_dir(root.join(".dart_tool")).unwrap();
        fs::write(root.join("pubspec.yaml"), "name: example\n").unwrap();
        fs::write(root.join(".dart_tool/package_config.json"), "{}").unwrap();
        fs::write(output.join("build/cache.dill"), "").unwrap();
        assert_eq!(super::super::recognize(&output, &parent).unwrap(), None);
        fs::write(
            output.join("build/fedcba9876543210fedcba9876543210.cache.dill.track.dill"),
            "",
        )
        .unwrap();
        assert_eq!(
            super::super::recognize(&output, &parent)
                .unwrap()
                .map(|found| found.rule),
            Some(Match::build("flutter test"))
        );
        assert_eq!(super::super::recognize(&parent, root).unwrap(), None);
    }
}
