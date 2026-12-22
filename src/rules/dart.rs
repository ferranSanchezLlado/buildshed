//! Dart and Flutter package state, build-runner output, and test caches.
use super::{Context, Match, any, directory, file, layout, lower_hex};
use crate::protection::Protection;
use std::{fs, path::Path};

pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let (parent, output) = (ctx.parent, ctx.output);
    match ctx.name {
        ".dart_tool" if file(parent, "pubspec.yaml") && file(output, "package_config.json") => {
            let state = Match::cache("dart pub get or flutter pub get; rerun project generators");
            // sqflite's default databases and the browser profile of `flutter run`.
            let data = any(output, &["sqflite_common_ffi/", "chrome-device/"]);
            Some(if data {
                state.protected(Protection::UnexpectedEntry)
            } else {
                state
            })
        }
        "build"
            if layout(parent, &[".dart_tool"])
                .is_some_and(|project| file(project, "pubspec.yaml"))
                && file(output, "asset_graph.json")
                && file(output, "entrypoint/build.dart") =>
        {
            Some(Match::build("dart run build_runner build"))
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

/// Checks for a Flutter test kernel cache file in the expected build subdirectory.
fn flutter_test_kernel(output: &Path) -> bool {
    if !directory(output, "build") {
        return false;
    }
    fs::read_dir(output.join("build")).is_ok_and(|mut entries| {
        entries.any(|entry| {
            entry.is_ok_and(|entry| {
                let name = entry.file_name();
                let Some((digest, suffix)) = name.to_str().and_then(|name| name.split_once('.'))
                else {
                    return false;
                };
                lower_hex(digest.as_bytes(), 32)
                    && matches!(suffix, "cache.dill" | "cache.dill.track.dill")
                    && entry.file_type().is_ok_and(|kind| kind.is_file())
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
