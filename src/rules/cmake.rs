//! Recognizes configured CMake build directories.
use super::{Context, file};
use std::path::Path;

/// CMake project marker.
pub(super) const MANIFESTS: &[&str] = &["CMakeLists.txt"];
const HINT: &str = "configure and build with the project's CMake options";

/// Matches conventional build directories containing generated CMake metadata.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    Ok((matches!(ctx.name, "build" | "out")
        && file(ctx.parent, "CMakeLists.txt")
        && (file(ctx.output, "CMakeCache.txt")
            || (file(ctx.output, "cmake_install.cmake")
                && (file(ctx.output, "CMakeFiles/cmake.check_cache")
                    || file(ctx.output, "CMakeFiles/TargetDirectories.txt")))))
    .then(|| super::Match::build(HINT)))
}

/// CMake records both sides of `cmake -S SOURCE -B OUTPUT` in its cache.
/// Compare those paths with directories already reached by the scanner; never
/// follow a path supplied by the cache to establish ownership.
pub(super) fn configured(ctx: &Context<'_>) -> Option<super::Match> {
    if !file(ctx.output, "CMakeCache.txt") || !file(ctx.output, "CMakeFiles/cmake.check_cache") {
        return None;
    }
    let bytes = crate::file_io::read_regular(&ctx.output.join("CMakeCache.txt"), 512 * 1024)?;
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
    let owner = ctx
        .parent
        .ancestors()
        .take_while(|p| p.starts_with(ctx.scope))
        .find(|p| file(p, "CMakeLists.txt"))?;
    (source == owner).then(|| super::Match::build(HINT))
}

#[cfg(test)]
mod tests {
    use super::recognize;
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
        assert!(super::configured(&context(owner)).is_some());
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
        assert!(recognize(&ctx).unwrap().is_some());

        fs::remove_file(output.join("CMakeFiles/cmake.check_cache")).unwrap();
        assert!(recognize(&ctx).unwrap().is_none());
        fs::write(output.join("Makefile"), "").unwrap();
        fs::write(output.join("build.ninja"), "").unwrap();
        assert!(recognize(&ctx).unwrap().is_none());
        fs::write(output.join("CMakeFiles/TargetDirectories.txt"), "").unwrap();
        assert!(recognize(&ctx).unwrap().is_some());

        fs::remove_file(output.join("CMakeFiles/TargetDirectories.txt")).unwrap();
        fs::remove_file(output.join("cmake_install.cmake")).unwrap();
        fs::write(output.join("Makefile"), "").unwrap();
        assert!(recognize(&ctx).unwrap().is_none());
    }
}
