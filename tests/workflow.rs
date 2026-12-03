//! End-to-end preview and cleanup behavior, including protected and review-only paths.

use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(args: &[&Path], success: bool) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.success(), success, "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn project(root: &Path) {
    fs::create_dir_all(root.join("target/release")).unwrap();
    for name in [
        "Cargo.toml",
        "target/.rustc_info.json",
        "target/release/app",
    ] {
        fs::write(root.join(name), name).unwrap();
    }
}

#[test]
fn bare_invocation_previews_and_clean_reports_only_deletions() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let target = root.join("app/target");
    let protected = root.join("kept/target/release/app");
    let review = root.join(".DS_Store");
    project(&root.join("kept"));
    fs::write(root.join("kept/target/.purgokeep"), "").unwrap();
    fs::write(&review, "keep").unwrap();

    // Cover the explicit directory and the implicit current directory.
    for explicit_root in [true, false] {
        project(&root.join("app"));
        let invoke = |command: Option<&str>| {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_purgo"));
            cmd.current_dir(root).args(command);
            if explicit_root {
                cmd.arg(root);
            }
            let output = cmd.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        let bare = invoke(None);
        assert_eq!(bare, invoke(Some("scan")));
        for label in ["CANDIDATE", "PROTECTED", "REVIEW"] {
            assert!(bare.contains(label), "{bare}");
        }
        assert!(target.is_dir());
        let clean = invoke(Some("clean"));
        let lines: Vec<_> = clean.lines().collect();
        assert_eq!(lines.len(), 2, "{clean}");
        assert!(
            lines[0].starts_with("DELETED ")
                && lines[0].contains(&format!("{:?}", Path::new("app").join("target"))),
            "{clean}"
        );
        assert!(lines[1].starts_with("Deleted 1 output "), "{clean}");
        for label in ["CANDIDATE", "PROTECTED", "REVIEW"] {
            assert!(!clean.contains(label), "{clean}");
        }
        assert!(!target.exists());
        assert!(protected.is_file() && review.is_file());
    }
}

#[test]
fn explicit_clean_reporting_options_restore_preview() {
    for flags in [
        &["--verbose"][..],
        &["--large-mib", "50"],
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        &["--compress-large=3"],
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        project(root);
        fs::write(root.join(".DS_Store"), "metadata").unwrap();
        let mut args = vec![Path::new("clean"), root];
        args.extend(flags.iter().map(Path::new));
        let report = run(&args, true);
        assert!(
            report.contains("CANDIDATE") && report.contains("REVIEW"),
            "{flags:?}: {report}"
        );
        assert!(report.contains("Deleted 1 output"), "{report}");
        assert!(!root.join("target").exists() && root.join(".DS_Store").exists());
    }
}

#[test]
fn configured_and_environment_cargo_target_dirs_clean_only_the_selected_output() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let project = root.join("nested/app");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    assert!(
        Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\n",
    )
    .unwrap();
    fs::create_dir_all(project.join(".cargo")).unwrap();
    fs::write(
        project.join(".cargo/config.toml"),
        "[build]\ntarget-dir='artifacts'\n",
    )
    .unwrap();
    fs::write(root.join(".gitignore"), "/nested/app/artifacts/\n/nested/app/target/\n/nested/app/env-out/\n/nested/app/relative-out/\n").unwrap();

    let configured = project.join("artifacts");
    let default = project.join("target");
    for output in [&configured, &default] {
        fs::create_dir_all(output).unwrap();
        fs::write(output.join(".rustc_info.json"), "{}").unwrap();
    }

    let configured_run = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .current_dir(&outside)
        .env_remove("CARGO_TARGET_DIR")
        .args(["clean", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(configured_run.status.success(), "{configured_run:?}");
    assert!(
        !configured.exists(),
        "static config output should be cleaned"
    );
    assert!(
        default.exists(),
        "configured output suppresses default target"
    );

    let env_output = project.join("env-out");
    fs::create_dir_all(&env_output).unwrap();
    fs::write(env_output.join(".rustc_info.json"), "{}").unwrap();
    let absolute_run = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .current_dir(&outside)
        .env("CARGO_TARGET_DIR", &env_output)
        .args(["clean", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(absolute_run.status.success(), "{absolute_run:?}");
    assert!(
        !env_output.exists(),
        "absolute env path works when cwd is outside project"
    );
    assert!(default.exists());

    let relative_output = project.join("relative-out");
    fs::create_dir_all(&relative_output).unwrap();
    fs::write(relative_output.join(".rustc_info.json"), "{}").unwrap();
    let out_of_scope_relative = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .current_dir(&outside)
        .env("CARGO_TARGET_DIR", "relative-out")
        .args(["clean", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out_of_scope_relative.status.success(),
        "{out_of_scope_relative:?}"
    );
    assert!(
        relative_output.exists(),
        "relative environment path outside owning project is rejected"
    );
    let relative_run = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .current_dir(&project)
        .env("CARGO_TARGET_DIR", "relative-out")
        .args(["clean", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(relative_run.status.success(), "{relative_run:?}");
    assert!(
        !relative_output.exists(),
        "relative env path resolves from child cwd"
    );
    assert!(
        default.exists(),
        "neither config nor default output is bypassed"
    );
}

#[test]
fn composer_vendor_environment_is_resolved_for_each_nearest_project() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    for package in ["one", "nested/two"] {
        let project = root.join(package);
        fs::create_dir_all(project.join("deps/composer")).unwrap();
        fs::write(project.join("composer.json"), "{}").unwrap();
        fs::write(project.join("composer.lock"), "{}").unwrap();
        fs::write(project.join("deps/composer/installed.json"), "{}").unwrap();
        fs::create_dir_all(project.join("vendor/composer")).unwrap();
        fs::write(project.join("vendor/composer/installed.json"), "{}").unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .current_dir(outside)
        .env("COMPOSER_VENDOR_DIR", "deps")
        .args(["clean", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    for package in ["one", "nested/two"] {
        let project = root.join(package);
        assert!(
            !project.join("deps").exists(),
            "env path should be project-relative"
        );
        assert!(
            project.join("vendor").exists(),
            "env override suppresses default vendor"
        );
    }
}

#[test]
fn current_output_is_protected_but_sibling_output_can_be_cleaned() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let current = root.join("current");
    let sibling = root.join("sibling");
    project(&current);
    project(&sibling);

    for (command, cwd) in [
        ("scan", current.join("target")),
        ("clean", current.join("target/release")),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
            .current_dir(cwd)
            .arg(command)
            .arg(root)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let report = String::from_utf8(output.stdout).unwrap();
        if command == "scan" {
            assert!(
                report.contains("PROTECTED") && report.contains("1 candidates"),
                "{report}"
            );
        } else {
            assert!(report.contains("Deleted 1 output"), "{report}");
        }
        assert!(current.join("target/release/app").is_file());
        assert_eq!(sibling.join("target").exists(), command == "scan");
    }
}

#[test]
fn nested_project_scan_clean_is_permanent_and_repeatable() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("archive");
    let app = root.join("nested/app");
    project(&app);
    fs::create_dir(app.join("release")).unwrap();
    fs::write(app.join("release/custom"), "irreplaceable").unwrap();
    let report = run(
        &["scan".as_ref(), &root, "--large-mib".as_ref(), "0".as_ref()],
        true,
    );
    let custom_report_path = Path::new("nested")
        .join("app")
        .join("release")
        .join("custom");
    assert!(
        report.contains("1 candidates") && report.contains(&format!("{custom_report_path:?}")),
        "{report}"
    );
    assert!(app.join("target/release/app").exists());
    run(&["clean".as_ref(), &root], true);
    assert!(!app.join("target").exists());
    assert!(app.join("release/custom").exists());
    run(&["clean".as_ref(), &root], true);
    assert!(!app.join("target").exists());
}

#[test]
fn git_requires_ignored_and_untracked_with_no_nested_checkout() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    project(root);
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    git(&["init"]);
    let scan = || run(&["scan".as_ref(), root], true);
    assert!(scan().contains("[not ignored by Git]"));
    fs::write(root.join(".gitignore"), "/target/\n").unwrap();
    assert!(scan().contains("1 candidates"));
    fs::create_dir(root.join("target/release/.git")).unwrap();
    assert!(scan().contains("[contains version control metadata]"));
    fs::remove_dir(root.join("target/release/.git")).unwrap();
    git(&["add", "-f", "target/release/app"]);
    assert!(scan().contains("[contains tracked files]"));
}

#[test]
fn keep_marker_protects_the_whole_candidate_but_not_siblings() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    for package in ["patched", "unmodified"] {
        let project = root.join(package);
        fs::create_dir_all(project.join("node_modules/lib")).unwrap();
        for file in [
            "package.json",
            "package-lock.json",
            "node_modules/.package-lock.json",
            "node_modules/lib/edited.js",
        ] {
            fs::write(project.join(file), "content").unwrap();
        }
    }
    fs::write(root.join("patched/node_modules/lib/.purgokeep"), "").unwrap();
    let report = run(&["clean".as_ref(), root, "--verbose".as_ref()], true);
    assert!(
        report.contains("[keep marker]") && report.contains("Deleted 1 output"),
        "{report}"
    );
    assert!(root.join("patched/node_modules/lib/edited.js").exists());
    assert!(!root.join("unmodified/node_modules").exists());
}

#[test]
fn project_keep_marker_applies_even_when_started_inside_its_subtree() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    project(&root.join("subproject"));
    fs::write(root.join(".purgokeep"), "").unwrap();
    for start in [root.to_owned(), root.join("subproject")] {
        let report = run(&["clean".as_ref(), &start, "--verbose".as_ref()], true);
        assert!(
            report.contains("\".\"  [keep marker]") && report.contains("Deleted 0 outputs"),
            "{report}"
        );
        assert!(root.join("subproject/target/release/app").is_file());
    }
}

#[test]
fn large_file_threshold_is_inclusive_and_review_only() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let exact = root.join("exact.bin");
    let below = root.join("below.bin");
    fs::write(&exact, vec![b'x'; 1024 * 1024]).unwrap();
    fs::write(&below, vec![b'x'; 1024 * 1024 - 1]).unwrap();

    let report = run(
        &["scan".as_ref(), root, "--large-mib".as_ref(), "1".as_ref()],
        true,
    );
    assert!(report.contains("REVIEW") && report.contains("exact.bin"));
    assert!(!report.contains("below.bin"));
    assert!(report.contains("0 candidates"));
    assert!(exact.exists() && below.exists());
    run(
        &["clean".as_ref(), root, "--large-mib".as_ref(), "1".as_ref()],
        true,
    );
    assert!(exact.exists() && below.exists());
}

#[test]
fn small_cache_markers_and_project_reports_are_review_only() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let reports = [
        "rust/session.profraw",
        "python/.coverage",
        "dotnet/build.binlog",
        "TestResults/run.trx",
        "web/cache.tsbuildinfo",
        "php/.phpunit.result.cache",
        ".ipynb_checkpoints/notes-checkpoint.ipynb",
        "other/CACHEDIR.TAG",
        "other/.DS_Store",
        "other/Thumbs.db",
    ];
    let unrelated = [
        "other/session.profraw",
        "other/coverage.xml",
        "other/notes-checkpoint.ipynb",
    ];
    for path in reports.iter().chain(&unrelated).chain(&[
        "rust/Cargo.toml",
        "python/pyproject.toml",
        "dotnet/App.csproj",
        "web/tsconfig.json",
        "php/composer.json",
    ]) {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "preserve").unwrap();
    }
    fs::write(
        root.join("other/CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )
    .unwrap();
    let report = run(&["clean".as_ref(), root, "--verbose".as_ref()], true);
    for path in reports {
        assert!(
            report.contains(&format!(
                "{:?}",
                Path::new(path).components().collect::<std::path::PathBuf>()
            )),
            "{report}"
        );
        assert!(root.join(path).exists());
    }
    for path in unrelated {
        assert!(
            !report.contains(&format!(
                "{:?}",
                Path::new(path).components().collect::<std::path::PathBuf>()
            )),
            "{report}"
        );
        assert!(root.join(path).exists());
    }
    assert!(report.contains("Deleted 0 outputs"));
}

#[test]
fn pester_report_is_review_only_even_below_threshold() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let report_path = root.join("TestResults.xml");
    fs::write(&report_path, "<tests/>").unwrap();
    fs::write(root.join("Example.Tests.ps1"), "Describe 'example' {}").unwrap();

    let report = run(
        &["scan".as_ref(), root, "--large-mib".as_ref(), "50".as_ref()],
        true,
    );
    assert!(report.contains("REVIEW") && report.contains("TestResults.xml"));
    assert!(report.contains("0 candidates"));

    run(
        &["clean".as_ref(), root, "--large-mib".as_ref(), "0".as_ref()],
        true,
    );
    assert!(report_path.exists());
    assert!(root.join("Example.Tests.ps1").exists());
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

    let scan = run(&["scan".as_ref(), &root], true);
    assert!(scan.contains("1 candidates"));

    run(&["clean".as_ref(), &root], true);
    assert!(!root.join("target").exists());
    assert!(outside.join("release/app").exists());
}

#[test]
fn colocated_jujutsu_workspace_protects_ignored_outputs_and_metadata() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    project(root);
    project(&root.join(".jj"));
    assert!(
        Command::new("git")
            .current_dir(root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.join(".gitignore"), "/target/\n").unwrap();
    let report = run(&["clean".as_ref(), root, "--verbose".as_ref()], true);
    assert!(report.contains("PROTECTED") && report.contains("Deleted 0 outputs"));
    assert!(root.join("target/release/app").exists());
    assert!(root.join(".jj/target/release/app").exists());
}

#[test]
fn clean_removes_recognized_venv_but_preserves_similarly_named_directory() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let venv = root.join(".venv");
    let similarly_named = root.join("custom-venv");
    fs::write(root.join("requirements.txt"), "example==1.0").unwrap();
    for dir in [&venv, &similarly_named] {
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("pyvenv.cfg"), "home = /usr/bin").unwrap();
        fs::write(dir.join("bin/python"), "python").unwrap();
    }

    run(&["clean".as_ref(), root], true);

    assert!(!venv.exists());
    assert!(similarly_named.join("bin/python").exists());
}

#[test]
fn clean_preserves_nested_project_inside_cargo_target() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("project");
    project(&root);
    let nested = root.join("target/generated-crate");
    project(&nested);

    run(&["clean".as_ref(), &root], true);

    assert!(nested.join("Cargo.toml").exists());
    assert!(nested.join("target/release/app").exists());
    assert!(root.join("target/.rustc_info.json").exists());
}
