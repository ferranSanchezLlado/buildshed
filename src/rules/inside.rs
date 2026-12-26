//! What build tools write into their outputs that would otherwise protect them: copies of
//! manifests, and what looks like a repository.

use super::{file::read_prefix, marker};
use crate::fs::{list::list, read_regular};
use std::{ffi::OsStr, path::Path};

/// Manifests a build tool wrote itself don't mark a nested project: CMake's
/// Makefiles, and the CMake projects that Meson generates to look up dependencies,
/// FetchContent to download them, and scikit-build to probe the linker. The
/// first bytes of the file must say so. Dune copies those of the project, and Gradle
/// unpacks archives with some of their own.
pub(crate) fn generated_manifest(dir: &Path, name: &OsStr) -> bool {
    // The first is that of Gradle 7 and earlier.
    let unpacked = |dir: &Path| {
        dir.ends_with("build/tmp/expandedArchives") || dir.ends_with("build/tmp/.cache/expanded")
    };
    if dir
        .ancestors()
        .any(|dir| unpacked(dir) || dune_context(dir))
    {
        return true;
    }
    let start = || read_prefix(&dir.join(name), 2048).unwrap_or_default();
    if name == "Makefile" {
        return start().starts_with(b"# CMAKE generated file: DO NOT EDIT!");
    }
    if name != "CMakeLists.txt" {
        return false;
    }
    let mut parents = dir.iter().rev().map(|name| name.to_str().unwrap_or(""));
    let parents: [&str; 6] = std::array::from_fn(|_| parents.next().unwrap_or(""));
    let projects = match parents {
        [_, "meson-private", ..] => vec!["MesonTemp ".into(), "CompInfo ".into()],
        [subbuild, "_deps", ..] => {
            let dependency = subbuild.strip_suffix("-subbuild").unwrap_or("");
            vec![format!("{dependency}-populate NONE)")]
        }
        ["src", _, _, _, project, "CMakeTmp"] => vec![format!("{project} C)")],
        _ => return false,
    };
    start()
        .split(|&byte| byte == b'\n')
        .find_map(|line| line.trim_ascii_start().strip_prefix(b"project("))
        .is_some_and(|line| {
            projects
                .iter()
                .any(|name| line.starts_with(name.as_bytes()))
        })
}

/// Whether `dir` is the default context in Dune's `_build`, or what it installs.
/// Dune deletes whatever else it finds there, but nothing elsewhere in `_build`.
fn dune_context(dir: &Path) -> bool {
    (dir.ends_with("_build/default") || dir.ends_with("_build/install"))
        && dir.parent().is_some_and(|build| marker(build, ".db=DUNE-"))
}

/// Whether `dir/name` is what Dune writes to stop Git and Mercurial from looking
/// for a repository above its sandboxes: an empty `.git`, and an `.hg` with
/// nothing but this `requires`.
pub(crate) fn sandbox_guard(dir: &Path, name: &OsStr) -> bool {
    let path = dir.join(name);
    dir.ends_with("_build/.sandbox")
        && (name == ".git" && read_regular(&path, 0).is_some()
            || name == ".hg"
                && list(&path).is_ok_and(|entries| entries.len() == 1)
                && read_regular(&path.join("requires"), 64)
                    .is_some_and(|text| text == b"Escaping the Dune sandbox"))
}

/// Whether `dir` is one of the repositories that npm's `current-git-branch` ships to
/// test itself. TanStack's tools need that package.
pub(crate) fn published_repository(dir: &Path) -> bool {
    dir.ends_with("git")
        && dir
            .ancestors()
            .nth(2)
            .is_some_and(|dir| dir.ends_with("node_modules/current-git-branch/test/fixtures"))
}

#[cfg(test)]
mod tests {
    use crate::{
        fs::tree::{Measurement::*, TreeKind, tree_size},
        protection::Protection,
        rules::tests::write,
    };
    use std::fs;

    #[test]
    fn manifests_written_by_build_tools_are_not_nested_projects() {
        let temp = tempfile::tempdir().unwrap();
        let measure = || tree_size(temp.path(), TreeKind::BuildOutput).unwrap();
        let write = |dir: &str, text: &str| {
            let dir = temp.path().join(dir);
            write(&dir.join("CMakeLists.txt"), text);
            dir
        };
        let dependency =
            "\ncmake_minimum_required(VERSION ${CMAKE_VERSION})\nproject(MesonTemp LANGUAGES C)\n";
        write("meson-private/cmake_ZLIB", dependency);
        write(
            "meson-private/__CMake_compiler_info__",
            "\ncmake_minimum_required(VERSION 3.10)\nproject(CompInfo C CXX)\n",
        );
        assert!(matches!(measure(), Bytes(_)));
        // FetchContent's download of a dependency, and scikit-build's linker probe.
        write(
            "_deps/fmt-subbuild",
            &format!(
                "# License\n{}\ncmake_minimum_required(VERSION 3.31.6)\nproject(fmt-populate NONE)\n",
                "# comment\n".repeat(60)
            ),
        );
        write(
            "CMakeTmp/weak_link/no_flag/MODULE/SHARED/src",
            "\n      cmake_minimum_required(VERSION 3.31.6)\n      project(weak_link C)\n",
        );
        assert!(matches!(measure(), Bytes(_)));
        // Neither the place nor the text is enough alone.
        let handwritten = "cmake_minimum_required(VERSION 3.10)\nproject(local CXX)\n";
        for (dir, text) in [
            ("meson-private/local", handwritten),
            ("subprojects/zlib", dependency),
            ("_deps/zlib", dependency),
            ("CMakeTmp/local", handwritten),
        ] {
            let project = write(dir, text);
            assert_eq!(measure(), Protected(Protection::ProjectManifest), "{dir}");
            fs::remove_dir_all(project).unwrap();
        }
    }

    #[test]
    fn what_a_package_or_an_archive_holds_is_not_the_users_own() {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("output");
        let measured = || tree_size(&output, TreeKind::BuildOutput).unwrap();
        for (known, other, part, reason) in [
            (
                "node_modules/current-git-branch/test/fixtures/master/git",
                "node_modules/current-git-branch/git",
                &["HEAD", "objects/a", "refs/a"][..],
                Protection::GitAdministrativeDirectory,
            ),
            (
                "build/tmp/expandedArchives/agent.jar_1/META-INF",
                "build/tmp/agent.jar_1/META-INF",
                &["pom.xml"],
                Protection::ProjectManifest,
            ),
            (
                "build/tmp/.cache/expanded/zip_1/META-INF",
                "build/tmp/expanded/META-INF",
                &["pom.xml"],
                Protection::ProjectManifest,
            ),
        ] {
            for name in part {
                write(&output.join(known).join(name), "");
            }
            assert!(matches!(measured(), Bytes(_)), "{known}");
            for name in part {
                write(&output.join(other).join(name), "");
            }
            assert_eq!(measured(), Protected(reason), "{other}");
            fs::remove_dir_all(&output).unwrap();
        }
    }
}
