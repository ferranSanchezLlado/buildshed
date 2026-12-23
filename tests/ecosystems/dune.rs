use crate::common::{candidates, write};
use std::{fs, path::Path};

#[test]
fn dune_copies_and_guards_do_not_protect_its_build_but_other_projects_do() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let build = root.join("_build");
    write(&root.join("dune-project"), "(lang dune 3.25)\n");
    write(&build.join(".db"), "DUNE-WORKSPACE-CACHEv5:\0");
    for copy in ["default/dune-project", "default/doc/Makefile"] {
        write(&build.join(copy), "");
    }
    write(&build.join(".sandbox/.git"), "");
    let requires = build.join(".sandbox/.hg/requires");
    write(&requires, "Escaping the Dune sandbox");
    assert_eq!(candidates(root), [Path::new("_build")]);

    for (dir, file) in [
        ("mine", "dune-project"),
        ("default/vendor", ".git/HEAD"),
        (".sandbox/0a1b", ".git"),
        (".sandbox/.hg/store", "data"),
        (".sandbox/.svn", "wc.db"),
    ] {
        write(&build.join(dir).join(file), "");
        assert!(candidates(root).is_empty(), "{dir}/{file}");
        fs::remove_dir_all(build.join(dir)).unwrap();
    }
    for (path, real) in [
        (build.join(".sandbox/.git"), "gitdir: ../../repo\n"),
        (requires, "revlogv1\nstore\n"),
    ] {
        let guard = fs::read(&path).unwrap();
        fs::write(&path, real).unwrap();
        assert!(candidates(root).is_empty(), "{path:?}");
        fs::write(&path, guard).unwrap();
    }
    assert_eq!(candidates(root), [Path::new("_build")]);
}

#[test]
fn a_project_in_a_directory_named_like_dunes_is_protected() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("_build/default");
    let build = project.join("build");
    write(&project.join("CMakeLists.txt"), "");
    write(&build.join("CMakeCache.txt"), "");
    write(&temp.path().join("_build/.db"), "SQLite format 3\0");
    assert_eq!(candidates(temp.path()), [Path::new("_build/default/build")]);
    write(&build.join("mine/CMakeLists.txt"), "project(mine)");
    assert!(candidates(temp.path()).is_empty());
}
