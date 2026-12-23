//! CMake builds with dependencies that FetchContent downloaded.
use crate::common::{candidates, git, repo, run_ok, set_modified, write};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tempfile::tempdir;

const URL: &str = "https://example.com/dep";
const BUILD: &str = "project/build";
const SOURCE: &str = "project/build/_deps/dep-src";
const STAMPS: &str =
    "project/build/_deps/dep-subbuild/dep-populate-prefix/src/dep-populate-stamp/dep-populate-";

/// `root/path` as CMake writes it.
fn recorded(root: &Path, path: &str) -> String {
    let path = root.canonicalize().unwrap().join(path);
    path.to_str().unwrap().trim_start_matches(r"\\?\").into()
}

fn stamp(root: &Path, name: &str) -> PathBuf {
    root.join(format!("{STAMPS}{name}"))
}

/// A project whose build downloaded `dep`, and says so in CMake's words.
fn project(root: &Path, record: &str, origin: &str) {
    write(&root.join("project/CMakeLists.txt"), "project(app)");
    write(&root.join(BUILD).join("CMakeCache.txt"), "");
    let list = "cmake_minimum_required(VERSION 3.31.6)\nproject(dep-populate NONE)\n";
    let subbuild = root.join(BUILD).join("_deps/dep-subbuild/CMakeLists.txt");
    write(&subbuild, list);
    let source = recorded(root, SOURCE);
    write(
        &stamp(root, record),
        format!("# This is a generated file.\n\nsource_dir={source}\n{origin}={URL}\n"),
    );
}

/// Clones `dep` as CMake does, at a tag that no branch contains.
fn clone(root: &Path) -> PathBuf {
    let (upstream, source) = (root.join("upstream"), root.join(SOURCE));
    repo(&upstream);
    write(&upstream.join("CMakeLists.txt"), "project(dep)");
    git(&upstream, &["add", "."]);
    git(&upstream, &["commit", "-m", "release"]);
    git(&upstream, &["tag", "v1"]);
    git(&upstream, &["reset", "--hard", "HEAD~"]);
    let mirror = upstream.to_str().unwrap().replace('\\', "/");
    let mirror = format!("url.{mirror}.insteadOf={URL}");
    let target = source.to_str().unwrap();
    git(
        root,
        &["-c", &mirror, "clone", "--no-checkout", URL, target],
    );
    git(&source, &["config", "user.email", "test@example.com"]);
    git(&source, &["config", "user.name", "Test"]);
    git(&source, &["checkout", "v1", "--"]);
    source
}

#[test]
fn a_cloned_dependency_goes_with_the_build_only_if_nothing_else_is_in_it() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    project(root, "gitclone-lastrun.txt", "repository");
    let source = clone(root);
    let offered = || candidates(root) == [Path::new(BUILD)];
    assert!(offered());

    // A changed file, then the same change stashed.
    write(&source.join("CMakeLists.txt"), "project(patched)");
    assert!(!offered());
    git(&source, &["stash"]);
    assert!(!offered());
    fs::remove_dir_all(&source).unwrap();
    fs::remove_dir_all(root.join("upstream")).unwrap();

    // A commit that only a local tag still names.
    let source = clone(root);
    assert!(offered());
    git(&source, &["commit", "--allow-empty", "-m", "mine"]);
    git(&source, &["tag", "mine"]);
    git(&source, &["checkout", "v1"]);
    assert!(!offered());
    fs::remove_dir_all(&source).unwrap();
    fs::remove_dir_all(root.join("upstream")).unwrap();

    // The clone of something else than CMake recorded.
    clone(root);
    let record = stamp(root, "gitclone-lastrun.txt");
    let text = fs::read_to_string(&record).unwrap();
    for (from, to) in [(URL, "https://example.com/fork"), ("dep-src", "other-src")] {
        write(&record, text.replace(from, to));
        assert!(!offered(), "{to}");
    }
    write(&record, text);
    assert!(offered());
    // What only this clone has, beside its history. The last case leaves its directory.
    let git_dir = root.join(SOURCE).join(".git");
    for (path, text) in [
        ("hooks/pre-commit", "#!/bin/sh\n"),
        ("info/exclude", "# mine\n*.local\n"),
        ("info/attributes", "*.c diff=mine\n"),
        ("modules/sub/HEAD", ""),
    ] {
        let (path, before) = (git_dir.join(path), fs::read(git_dir.join(path)).ok());
        write(&path, text);
        assert!(!offered(), "{path:?}");
        match before {
            Some(before) => write(&path, before),
            None => fs::remove_file(&path).unwrap(),
        }
    }
    fs::remove_dir_all(git_dir.join("modules")).unwrap();
    git(&git_dir.join("objects"), &["init", "--bare", "mine"]);
    assert!(!offered());
    fs::remove_dir_all(git_dir.join("objects/mine")).unwrap();
    assert!(offered());
    // A checkout that CMake knows nothing of.
    git(&root.join(BUILD), &["init", "mine"]);
    assert!(!offered());
}

#[test]
fn an_unpacked_dependency_goes_with_the_build_until_something_in_it_changes() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let file = root.join(SOURCE).join("CMakeLists.txt");
    project(root, "urlinfo.txt", "url(s)");
    write(&file, "project(dep)");
    let offered = || candidates(root) == [Path::new(BUILD)];
    assert!(!offered());
    write(&stamp(root, "download"), "");
    assert!(offered());

    set_modified(&file, SystemTime::now() + Duration::from_secs(60));
    assert!(!offered());
    set_modified(&file, SystemTime::now() - Duration::from_secs(60));
    assert_eq!(offered(), cfg!(windows));
    // Once everything was copied, that is no longer known.
    #[cfg(unix)]
    {
        crate::common::age(&root.join(SOURCE), 2);
        crate::common::age(&stamp(root, "download"), 1);
        assert!(offered());
    }
    // From a local path, this may be the last copy.
    let record = stamp(root, "urlinfo.txt");
    let text = fs::read_to_string(&record).unwrap();
    write(&record, text.replace(URL, "/home/me/dep.tar.gz"));
    // Headers only: nothing else in it would keep the build.
    fs::rename(&file, file.with_file_name("dep.h")).unwrap();
    let report = run_ok("scan", root, &["-v"]);
    let reason = "[contains a dependency changed since its download]";
    assert!(!offered() && report.contains(reason), "{report}");
}
