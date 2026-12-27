//! Safety guarantees that keep otherwise recognizable outputs from being deleted.

use crate::common::{buildshed, candidates, cargo_project, clean, node_output, ok, run_ok, write};
use std::{fs, path::Path};
use tempfile::tempdir;

#[test]
fn current_output_is_protected_but_sibling_output_can_be_cleaned() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let current = root.join("current");
    let sibling = root.join("sibling");
    cargo_project(&current);
    cargo_project(&sibling);

    let report = ok(buildshed("scan", root, &["-v"]).current_dir(current.join("target")));
    assert!(
        report.contains("PROTECTED") && report.contains("1 candidate,"),
        "{report}"
    );
    assert!(sibling.join("target").exists());
    let report = ok(buildshed("clean", root, &[]).current_dir(current.join("target/release")));
    assert!(report.contains("Deleted 1 output"), "{report}");
    assert!(current.join("target/release/app").is_file());
    assert!(!sibling.join("target").exists());
}

#[test]
fn keep_marker_protects_the_whole_candidate_but_not_siblings() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    for package in ["patched", "unmodified"] {
        node_output(&root.join(package), 16);
    }
    fs::write(root.join("patched/node_modules/lib/.buildshedkeep"), "").unwrap();
    let report = run_ok("clean", root, &["--verbose"]);
    assert!(
        report.contains("[keep marker]") && report.contains("Deleted 1 output"),
        "{report}"
    );
    assert!(root.join("patched/node_modules/lib/index.js").exists());
    assert!(!root.join("unmodified/node_modules").exists());
}

#[test]
fn project_keep_marker_applies_even_when_started_inside_its_subtree() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_project(&root.join("subproject"));
    // Found in any case, even where the filesystem tells them apart.
    fs::write(root.join(".BuildshedKeep"), "").unwrap();
    for start in [root.to_owned(), root.join("subproject")] {
        let report = run_ok("clean", &start, &["--verbose"]);
        assert!(
            report.contains("\".\"  [keep marker]") && report.contains("Nothing to clean."),
            "{report}"
        );
        assert!(root.join("subproject/target/release/app").is_file());
    }
}

#[test]
fn clean_preserves_nested_project_inside_cargo_target() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("project");
    cargo_project(&root);
    let nested = root.join("target/generated-crate");
    cargo_project(&nested);

    clean(&root);

    assert!(nested.join("Cargo.toml").exists());
    assert!(nested.join("target/release/app").exists());
    assert!(root.join("target/.rustc_info.json").exists());
}

#[test]
fn clean_removes_recognized_venv_but_preserves_similarly_named_directory() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let venv = root.join(".venv");
    let custom = root.join("env-3.12");
    let similarly_named = root.join("venv");
    fs::write(root.join("requirements.txt"), "example==1.0").unwrap();
    for dir in [&venv, &custom, &similarly_named] {
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("pyvenv.cfg"), "home = /usr/bin").unwrap();
        fs::write(dir.join("bin/python"), "python").unwrap();
    }
    fs::remove_file(similarly_named.join("pyvenv.cfg")).unwrap();

    clean(root);

    assert!(!venv.exists() && !custom.exists());
    assert!(similarly_named.join("bin/python").exists());
}

#[test]
fn venv_with_user_file_is_protected_with_its_contents() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let venv = root.join(".venv");
    let package = venv.join("lib/python3.14/site-packages/pkg");
    fs::write(root.join("requirements.txt"), "pkg==1.0").unwrap();
    fs::create_dir_all(package.join("__pycache__")).unwrap();
    fs::write(venv.join("pyvenv.cfg"), "home = /usr/bin").unwrap();
    fs::write(package.join("mod.py"), "").unwrap();
    fs::write(package.join("__pycache__/mod.cpython-314.pyc"), "").unwrap();
    fs::write(venv.join("notes.txt"), "keep me").unwrap();

    let report = run_ok("clean", root, &["--verbose"]);
    assert!(
        report.contains("[contains an entry its tool does not create]")
            && report.contains("Nothing to clean."),
        "{report}"
    );
    assert!(venv.join("notes.txt").is_file());
    assert!(package.join("__pycache__/mod.cpython-314.pyc").is_file());
}

#[cfg(unix)]
#[test]
fn symlinked_output_is_not_traversed_or_cleaned() {
    use std::os::unix::fs::symlink;

    let tmp = tempdir().unwrap();
    let root = tmp.path().join("project");
    let outside = tmp.path().join("outside-target");
    fs::create_dir_all(root.join("target")).unwrap();
    fs::create_dir_all(outside.join("release")).unwrap();
    fs::write(root.join("Cargo.toml"), "[package]").unwrap();
    fs::write(root.join("target/.rustc_info.json"), "{}").unwrap();
    fs::write(outside.join(".rustc_info.json"), "{}").unwrap();
    fs::write(outside.join("release/app"), "keep").unwrap();
    symlink(&outside, root.join("target/linked")).unwrap();

    let scan = run_ok("scan", &root, &[]);
    assert!(scan.contains("1 candidate,"));

    clean(&root);
    assert!(!root.join("target").exists());
    assert!(outside.join("release/app").exists());
}

/// Git ignores the whole output, so nothing else would tell that the file was there.
#[test]
fn a_file_of_the_users_at_the_top_of_an_output_keeps_it() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let kept = [
        "cargo/target/Plan.PDF",
        "run/target/shop.db",
        "node/node_modules/notes.txt",
        "server/target/shop.db",
    ];
    let gone = [
        // What Maven's JUnit provider writes, a published site, and documentation.
        "surefire/target/junit-platform-unique-ids-1.txt",
        "site/target/index.html",
        "site/target/notes.txt",
        "docs/target/doc/notes.txt",
        "package/node_modules/lib/notes.txt",
    ];
    write(&root.join("server/target/index.html"), "");
    for path in kept.iter().chain(&gone) {
        let path = root.join(path);
        let project = root.join(path.strip_prefix(root).unwrap().iter().next().unwrap());
        if path.iter().any(|name| name == "node_modules") {
            node_output(&project, 16);
        } else {
            cargo_project(&project);
        }
        write(&path, "");
    }
    let report = run_ok("clean", root, &["--verbose"]);
    let reason = "[has a file at its top that looks like your own, such as notes or a database]";
    assert_eq!(report.matches(reason).count(), kept.len(), "{report}");
    assert!(kept.iter().all(|path| root.join(path).exists()));
    assert!(gone.iter().all(|path| !root.join(path).exists()));
}

#[cfg(unix)]
#[test]
fn symlinked_project_file_is_not_dotnet_evidence() {
    use std::os::unix::fs::symlink;

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("obj")).unwrap();
    fs::write(root.join("obj/project.assets.json"), "{}").unwrap();
    symlink("obj/project.assets.json", root.join("fake.csproj")).unwrap();
    assert!(run_ok("scan", root, &[]).contains("0 candidates"));
}

#[test]
fn other_version_control_systems_protect_their_checkouts() {
    for marker in [".sl", ".pijul", ".fslckout", "_FOSSIL_"] {
        let temp = tempdir().unwrap();
        cargo_project(temp.path());
        fs::write(temp.path().join(marker), "").unwrap();
        let report = run_ok("clean", temp.path(), &[]);
        assert!(report.contains("Nothing to clean."), "{marker}: {report}");
    }
}

#[test]
fn a_bundle_is_refused_as_the_scan_root_and_above_it() {
    let temp = tempdir().unwrap();
    let bundle = temp.path().join("Foo.app");
    let project = bundle.join("Contents/Resources/project");
    write(&bundle.join("Contents/Info.plist"), "");
    cargo_project(&project);
    for root in [&bundle, &project] {
        let output = buildshed("clean", root, &[]).output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("application bundle"));
    }
    assert!(project.join("target").exists());
}

/// Packages ship files that look like build outputs, a whole `node_modules` included.
#[test]
fn nothing_inside_an_unclaimed_environment_is_a_candidate() {
    let environment = "virtualenv or Conda environment without a known way to recreate it";
    let installed = "installed packages, not build output";
    for (marker, reason) in [
        ("env/pyvenv.cfg", environment),
        ("env/conda-meta/history", environment),
        ("env/cache/download/sumdb/sum.golang.org/latest", installed),
    ] {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let shipped = "env/lib/python3.14/site-packages/pkg/templates/node";
        node_output(&root.join(shipped), 16);
        assert_eq!(
            candidates(root),
            [root
                .join(shipped)
                .join("node_modules")
                .strip_prefix(root)
                .unwrap()]
        );
        write(&root.join(marker), "");
        let report = run_ok("clean", root, &["--verbose"]);
        assert!(report.contains(&format!("\"env\"  [{reason}]")), "{report}");
        assert!(
            root.join(shipped)
                .join("node_modules/lib/index.js")
                .exists()
        );
        for start in ["env", shipped] {
            let report = run_ok("clean", &root.join(start), &["--verbose"]);
            assert!(
                report.contains(&format!("\".\"  [{installed}]")),
                "{start}: {report}"
            );
        }
    }
}

#[test]
fn only_tool_caches_are_candidates_inside_an_unclaimed_node_modules() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write(
        &root.join("package.json"),
        r#"{"devDependencies":{"webpack":"5"}}"#,
    );
    write(&root.join("node_modules/.cache/webpack/0.pack"), "");
    for package in [
        "native",
        "@scope/native",
        ".pnpm/native@1/node_modules/native",
    ] {
        cargo_project(&root.join("node_modules").join(package));
    }
    assert_eq!(candidates(root), [Path::new("node_modules/.cache/webpack")]);
    for package in ["native", "@scope/native"] {
        let package = root.join("node_modules").join(package);
        assert!(candidates(&package).is_empty(), "{package:?}");
    }
}
