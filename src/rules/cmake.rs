//! Recognizes configured CMake build directories.
use super::{Context, file};

/// CMake project marker.
pub(super) const MANIFESTS: &[&str] = &["CMakeLists.txt"];

/// Matches conventional build directories containing generated CMake metadata.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    Ok((matches!(ctx.name, "build" | "out")
        && file(ctx.parent, "CMakeLists.txt")
        && (file(ctx.output, "CMakeCache.txt")
            || (file(ctx.output, "cmake_install.cmake")
                && (file(ctx.output, "CMakeFiles/cmake.check_cache")
                    || file(ctx.output, "CMakeFiles/TargetDirectories.txt")))))
    .then(|| super::Match::build("configure and build with the project's CMake options")))
}

#[cfg(test)]
mod tests {
    use super::recognize;
    use crate::rules::Context;
    use std::fs;
    use tempfile::tempdir;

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
