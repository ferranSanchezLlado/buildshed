//! CMake build directories, by name or by what their cache records.
use crate::protection::Protection;
use crate::rules::{Context, Match, any, file, holds, owner};
use std::path::Path;

/// Matches `build` or `out` beside a `CMakeLists.txt`, holding CMake's cache or
/// its generated install metadata.
pub(crate) fn conventional(ctx: &Context<'_>) -> Option<Match> {
    (matches!(ctx.name, "build" | "out")
        && file(ctx.parent, "CMakeLists.txt")
        && (file(ctx.output, "CMakeCache.txt")
            || file(ctx.output, "cmake_install.cmake")
                && (file(ctx.output, "CMakeFiles/cmake.check_cache")
                    || file(ctx.output, "CMakeFiles/TargetDirectories.txt"))))
    .then(|| build(ctx.output))
}

/// Claims `output`, but keeps one where `menuconfig` saves the user's settings:
/// a build of Zephyr, NuttX, or ESP-IDF with a preset. Every such build writes
/// the file, and nothing beside it tells whether it was edited since. Zephyr's
/// sysbuild configures each image in a directory of its own.
fn build(output: &Path) -> Match {
    let settings = any(output, &[".config", "sdkconfig"])
        || holds(output, |path| path.ends_with("zephyr/.config"), 2);
    Match::build("configure and build with the project's CMake options")
        .protected_if(settings, Protection::SavedSettings)
}

/// Matches any build directory whose cache records it and its in-scope source.
///
/// CMake records both sides of `cmake -S SOURCE -B OUTPUT` in its cache. Compare
/// them with directories the scanner already reached; never follow a cached path.
pub(crate) fn configured(ctx: &Context<'_>) -> Option<Match> {
    if !file(ctx.output, "CMakeCache.txt") || !file(ctx.output, "CMakeFiles/cmake.check_cache") {
        return None;
    }
    let bytes = crate::fs::read_regular(&ctx.output.join("CMakeCache.txt"), 512 * 1024)?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let cached = |key| {
        let mut values = text.lines().filter_map(|line| line.strip_prefix(key));
        let value = values.next()?;
        values.next().is_none().then(|| Path::new(value))
    };
    if cached("CMAKE_CACHEFILE_DIR:INTERNAL=")? != ctx.output {
        return None;
    }
    let source = cached("CMAKE_HOME_DIRECTORY:INTERNAL=")?;
    let owner = owner(ctx.parent, ctx.scope, &["CMakeLists.txt"])?;
    (source == owner).then(|| build(ctx.output))
}

#[cfg(test)]
mod tests {
    use super::{Protection, conventional};
    use crate::rules::Context;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn custom_build_cache_names_both_sides_within_scope() {
        let tmp = tempdir().unwrap();
        let owner = tmp.path();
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
        fs::create_dir(output.join("zephyr")).unwrap();
        assert_eq!(protection(), None);
        fs::write(output.join("zephyr/.config"), "CONFIG_GPIO=y\n").unwrap();
        assert_eq!(protection(), Some(Protection::SavedSettings));
        assert!(super::configured(&context(&parent)).is_none());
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
        fs::create_dir(output.join("zephyr")).unwrap();
        fs::create_dir_all(output.join("mcuboot/zephyr")).unwrap();
        for settings in [
            "zephyr/.config",
            "mcuboot/zephyr/.config",
            ".config",
            "sdkconfig",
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
