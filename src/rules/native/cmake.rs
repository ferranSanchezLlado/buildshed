//! CMake build directories, by name or by what their cache records.
use super::recorded;
use crate::protection::Protection;
use crate::rules::{Context, Match, any, file, holds, installer, layout, plain, read_text, remote};
use crate::vcs::worktrees::untouched_clone;
use std::path::{Path, PathBuf};

/// Matches `build` or `out` beside a `CMakeLists.txt`, holding CMake's cache or
/// its generated install metadata.
pub(in crate::rules) fn conventional(ctx: &Context<'_>) -> Option<Match> {
    (matches!(ctx.name, "build" | "out")
        && file(ctx.parent, "CMakeLists.txt")
        && (file(ctx.output, "CMakeCache.txt")
            || file(ctx.output, "cmake_install.cmake")
                && (file(ctx.output, "CMakeFiles/cmake.check_cache")
                    || file(ctx.output, "CMakeFiles/TargetDirectories.txt"))))
    .then(|| build(ctx.output))
}

/// Claims `output`, but keeps one where `menuconfig` saves the user's settings:
/// a build of Zephyr, NuttX, ESP-IDF with a preset, Sound Open Firmware, or TF-M.
/// Every such build writes the file, and nothing beside it tells whether it was
/// edited since. Zephyr's sysbuild configures each image in a directory of its own.
fn build(output: &Path) -> Match {
    let settings = [
        "zephyr/.config",
        ".config",
        "sdkconfig",
        "generated/.config",
        "kconfig/.config",
    ];
    let settings =
        any(output, &settings) || holds(output, |path| path.ends_with("zephyr/.config"), 2);
    // Conan's toolchain goes with the build, and CMake's presets include it.
    let conan = any(
        output,
        &["conan_toolchain.cmake", "generators/conan_toolchain.cmake"],
    );
    let hint = if conan {
        "conan install, then configure and build with the project's CMake options"
    } else {
        "configure and build with the project's CMake options"
    };
    // CPack leaves its work beside the packages.
    let archive = |path: &Path| {
        let kind = path.extension().and_then(|kind| kind.to_str());
        matches!(
            kind,
            Some("zip" | "7z" | "gz" | "tgz" | "xz" | "bz2" | "zst")
        )
    };
    // Projects and `cpack -B` often name a directory in the build for both or the packages.
    let packaged = any(output, &["_CPack_Packages/", "*/_CPack_Packages/"])
        && holds(output, |path| installer(path) || archive(path), 1);
    Match::build(hint)
        .protected_if(packaged, Protection::ReleaseBuild)
        .protected_if(settings, Protection::SavedSettings)
}

/// Matches any build directory whose cache records it and its in-scope source.
///
/// CMake records both sides of `cmake -S SOURCE -B OUTPUT` in its cache. The source
/// lies beside the output in the `.cxx` of an Android module, for example.
pub(in crate::rules) fn configured(ctx: &Context<'_>) -> Option<Match> {
    if !file(ctx.output, "CMakeFiles/cmake.check_cache") {
        return None;
    }
    let text = read_text(&ctx.output.join("CMakeCache.txt"), 512 * 1024)?;
    let cached = |key| {
        let mut values = text.lines().filter_map(|line| line.strip_prefix(key));
        let value = values.next()?;
        values.next().is_none().then(|| Path::new(value))
    };
    let source = cached("CMAKE_HOME_DIRECTORY:INTERNAL=")?;
    let output = cached("CMAKE_CACHEFILE_DIR:INTERNAL=")?;
    recorded(ctx, output, source, "CMakeLists.txt").then(|| build(ctx.output))
}

/// A dependency in a build directory, as FetchContent downloaded it.
pub(crate) enum Download {
    /// A Git clone without changes, or anything else its remote does not have.
    Clone,
    /// An archive, unpacked before this stamp was written.
    Archive(PathBuf),
    /// Changed since, or of an origin that CMake does not record or is local.
    Unverified,
}

/// Judges `_deps/<name>-src` by the records CMake keeps of its downloads.
///
/// A dependency used from a directory of the user (`SOURCE_DIR`, or
/// `FETCHCONTENT_SOURCE_DIR_<NAME>`) has no record that names `source`.
pub(crate) fn download(source: &Path) -> Option<Download> {
    let build = layout(source, &["_deps", "*"])?;
    let name = source.file_name()?.to_str()?.strip_suffix("-src")?;
    // A build of its own does the download, unless policy CMP0168 is NEW.
    let subbuild =
        format!("_deps/{name}-subbuild/{name}-populate-prefix/src/{name}-populate-stamp");
    let direct = format!("CMakeFiles/fc-stamp/{name}");
    [
        (
            format!("{subbuild}/{name}-populate-"),
            format!("{subbuild}/{name}-populate-download"),
        ),
        (
            format!("{direct}/{name}-"),
            format!("{direct}/download.stamp"),
        ),
    ]
    .iter()
    .find_map(|(record, unpacked)| {
        // Written once the clone is complete.
        let clone = format!("{record}gitclone-lastrun.txt");
        if origin(build, &clone, "repository=", source)
            .is_some_and(|repository| untouched_clone(source, &repository).unwrap_or(false))
        {
            return Some(Download::Clone);
        }
        origin(build, &format!("{record}urlinfo.txt"), "url(s)=", source)?;
        file(build, unpacked).then(|| Download::Archive(build.join(unpacked)))
    })
    .or(Some(Download::Unverified))
}

/// Where CMake's `record` in `build` says that `source` came from, unless that
/// is a local path: this may be the last copy of what was there.
fn origin(build: &Path, record: &str, key: &str, source: &Path) -> Option<String> {
    if !file(build, record) {
        return None;
    }
    let text = read_text(&build.join(record), 64 * 1024)?;
    let value = |key| text.lines().find_map(|line| line.strip_prefix(key));
    let origin = value(key)?;
    (remote(origin) && Path::new(value("source_dir=")?) == plain(source)).then(|| origin.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Protection, conventional};
    use crate::rules::{Context, tests::write};
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn custom_build_cache_names_both_sides_within_scope() {
        let tmp = tempdir().unwrap();
        let owner = &tmp.path().join("project");
        let parent = owner.join("artifacts");
        let output = parent.join("debug");
        fs::create_dir_all(output.join("CMakeFiles")).unwrap();
        fs::write(owner.join("CMakeLists.txt"), "").unwrap();
        fs::write(output.join("CMakeFiles/cmake.check_cache"), "").unwrap();
        let cache = output.join("CMakeCache.txt");
        let text = format!(
            "CMAKE_HOME_DIRECTORY:INTERNAL={}\nCMAKE_CACHEFILE_DIR:INTERNAL={}\n",
            owner.display(),
            output.display()
        );
        fs::write(&cache, &text).unwrap();
        let context = |scope| Context {
            parent: &parent,
            output: &output,
            name: "debug",
            scope,
        };
        let protection = || super::configured(&context(owner)).unwrap().protection;
        assert_eq!(protection(), None);
        write(&output.join("app-1.0.tar.gz"), "");
        assert_eq!(protection(), None);
        fs::create_dir(output.join("_CPack_Packages")).unwrap();
        assert_eq!(protection(), Some(Protection::ReleaseBuild));
        fs::remove_file(output.join("app-1.0.tar.gz")).unwrap();
        assert_eq!(protection(), None);
        write(&output.join("packages/app-1.0.deb"), "");
        assert_eq!(protection(), Some(Protection::ReleaseBuild));
        fs::remove_dir(output.join("_CPack_Packages")).unwrap();
        fs::create_dir(output.join("packages/_CPack_Packages")).unwrap();
        assert_eq!(protection(), Some(Protection::ReleaseBuild));
        fs::remove_dir_all(output.join("packages")).unwrap();
        fs::create_dir(output.join("zephyr")).unwrap();
        assert_eq!(protection(), None);
        fs::write(output.join("zephyr/.config"), "CONFIG_GPIO=y\n").unwrap();
        assert_eq!(protection(), Some(Protection::SavedSettings));
        assert!(super::configured(&context(&parent)).is_none());
        // The source beside the output, inside it, and with a path that leads out.
        for (source, matches) in [
            ("standalone", true),
            ("artifacts/debug/src", false),
            ("artifacts/../../elsewhere", false),
        ] {
            let list = owner.join(source).join("CMakeLists.txt");
            write(&list, "");
            let home = format!("DIRECTORY:INTERNAL={}", owner.display());
            let text = text.replace(&home, &format!("{home}/{source}"));
            fs::write(&cache, text).unwrap();
            let found = super::configured(&context(owner)).is_some();
            assert_eq!(found, matches, "{source}");
        }
        // The tree was elsewhere, with the build at the same place in it, or at another.
        let old = |build: &str| {
            format!(
                "CMAKE_HOME_DIRECTORY:INTERNAL=/old/name\nCMAKE_CACHEFILE_DIR:INTERNAL={build}\n"
            )
        };
        for (build, matches) in [
            ("/old/name/artifacts/debug", true),
            ("/old/name/debug", false),
            ("/old/name/x/artifacts/debug", false),
            ("/old/artifacts/debug", false),
            ("/old/name", false),
        ] {
            fs::write(&cache, old(build)).unwrap();
            let found = super::configured(&context(owner)).is_some();
            assert_eq!(found, matches, "{build}");
        }
        fs::write(&cache, text.replace("debug", "release")).unwrap();
        assert!(super::configured(&context(owner)).is_none());
        fs::write(&cache, format!("{text}{text}")).unwrap();
        assert!(super::configured(&context(owner)).is_none());
    }

    #[test]
    fn generated_cmake_build_files_are_project_gated() {
        let root = tempdir().unwrap();
        let project = root.path();
        let output = project.join("build");
        fs::create_dir_all(&output).unwrap();
        fs::write(project.join("CMakeLists.txt"), "").unwrap();
        fs::create_dir_all(output.join("CMakeFiles")).unwrap();
        fs::write(output.join("cmake_install.cmake"), "").unwrap();
        fs::write(output.join("CMakeFiles/cmake.check_cache"), "").unwrap();
        let ctx = Context {
            parent: project,
            output: &output,
            name: "build",
            scope: project,
        };
        assert_eq!(conventional(&ctx).unwrap().protection, None);
        assert!(conventional(&ctx).unwrap().hint.starts_with("configure"));
        fs::create_dir(output.join("generators")).unwrap();
        fs::write(output.join("generators/conan_toolchain.cmake"), "").unwrap();
        assert!(
            conventional(&ctx)
                .unwrap()
                .hint
                .starts_with("conan install")
        );
        fs::create_dir(output.join("zephyr")).unwrap();
        fs::create_dir_all(output.join("mcuboot/zephyr")).unwrap();
        fs::create_dir(output.join("generated")).unwrap();
        fs::create_dir(output.join("kconfig")).unwrap();
        for settings in [
            "zephyr/.config",
            "mcuboot/zephyr/.config",
            ".config",
            "sdkconfig",
            "generated/.config",
            "kconfig/.config",
        ] {
            fs::write(output.join(settings), "").unwrap();
            let kept = conventional(&ctx).unwrap().protection;
            assert_eq!(kept, Some(Protection::SavedSettings), "{settings}");
            fs::remove_file(output.join(settings)).unwrap();
        }

        fs::remove_file(output.join("CMakeFiles/cmake.check_cache")).unwrap();
        assert!(conventional(&ctx).is_none());
        fs::write(output.join("Makefile"), "").unwrap();
        fs::write(output.join("build.ninja"), "").unwrap();
        assert!(conventional(&ctx).is_none());
        fs::write(output.join("CMakeFiles/TargetDirectories.txt"), "").unwrap();
        assert!(conventional(&ctx).is_some());

        fs::remove_file(output.join("CMakeFiles/TargetDirectories.txt")).unwrap();
        fs::remove_file(output.join("cmake_install.cmake")).unwrap();
        fs::write(output.join("Makefile"), "").unwrap();
        assert!(conventional(&ctx).is_none());
    }
}
