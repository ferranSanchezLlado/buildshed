//! Recognizes Dart and Flutter package, build-runner, and test outputs.
use super::{Context, Match, directory, file};
use std::{fs, path::Path};

/// Dart project marker.
pub(super) const MANIFESTS: &[&str] = &["pubspec.yaml"];

/// Matches Dart/Flutter generated output using project and tool markers.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    let (parent, output) = (ctx.parent, ctx.output);
    Ok(match ctx.name {
        ".dart_tool" if file(parent, "pubspec.yaml") && file(output, "package_config.json") => {
            Some(Match::cache(
                "dart pub get or flutter pub get; rerun project generators",
            ))
        }
        "build"
            if parent.ends_with(".dart_tool")
                && parent
                    .parent()
                    .is_some_and(|project| file(project, "pubspec.yaml"))
                && file(output, "asset_graph.json")
                && file(output, "entrypoint/build.dart") =>
        {
            Some(Match::build("dart run build_runner build"))
        }
        "test_cache"
            if parent.ends_with("build")
                && parent.parent().is_some_and(|project| {
                    file(project, "pubspec.yaml") && file(project, ".dart_tool/package_config.json")
                })
                && flutter_test_kernel(output) =>
        {
            Some(Match::build("flutter test"))
        }
        _ => None,
    })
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
                digest.len() == 32
                    && digest
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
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
    fn build_runner_requires_both_markers_inside_dart_tool() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let parent = root.join(".dart_tool");
        let output = parent.join("build");
        fs::create_dir_all(output.join("entrypoint")).unwrap();
        fs::write(root.join("pubspec.yaml"), "name: example\n").unwrap();
        fs::write(output.join("asset_graph.json"), "{}").unwrap();
        assert_eq!(super::super::recognize(&parent, &output).unwrap(), None);
        fs::write(output.join("entrypoint/build.dart"), "").unwrap();
        assert_eq!(
            super::super::recognize(&parent, &output).unwrap(),
            Some(Match::build("dart run build_runner build"))
        );
        let moved = root.join("build");
        fs::rename(&output, &moved).unwrap();
        assert_eq!(super::super::recognize(root, &moved).unwrap(), None);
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
        assert_eq!(super::super::recognize(&parent, &output).unwrap(), None);
        fs::write(
            output.join("build/fedcba9876543210fedcba9876543210.cache.dill.track.dill"),
            "",
        )
        .unwrap();
        assert_eq!(
            super::super::recognize(&parent, &output).unwrap(),
            Some(Match::build("flutter test"))
        );
        assert_eq!(super::super::recognize(root, &parent).unwrap(), None);
    }
}
