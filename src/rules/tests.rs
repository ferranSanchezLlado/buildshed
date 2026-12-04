//! Cross-ecosystem fixtures for signatures, near misses, and nested-project policies.

use super::{Match, NestedProjectPolicy, is_project_manifest, recognize};
use std::ffi::OsStr;
use std::fs;
use tempfile::tempdir;

#[test]
fn nested_project_gates_cover_build_outputs_but_not_dependency_or_env_dirs() {
    for name in [
        "Cargo.toml",
        "package.json",
        "pyproject.toml",
        "setup.py",
        "setup.cfg",
        "CMakeLists.txt",
        "pom.xml",
        "App.csproj",
        "App.fsproj",
        "App.vbproj",
        "App.VCXPROJ",
        "Project.toml",
        "JuliaProject.toml",
        ".terraform.lock.hcl",
        "composer.json",
        "project.pbxproj",
        "contents.xcworkspacedata",
        "meson.build",
        "MODULE.bazel",
        ".pre-commit-config.yaml",
        "Makefile",
        "makefile",
        "GNUmakefile",
    ] {
        assert!(is_project_manifest(OsStr::new(name)), "{name}");
    }
    for name in ["README.md", "package-lock.json", "project.assets.json"] {
        assert!(!is_project_manifest(OsStr::new(name)), "{name}");
    }
}

#[test]
fn cargo_markers_block_jvm_fallback_and_maven_precedes_sbt() {
    let root = tempdir().unwrap();
    let project = root.path();
    let output = project.join("target");
    fs::create_dir_all(output.join("maven-status")).unwrap();
    fs::create_dir(output.join("streams")).unwrap();
    let pom = project.join("pom.xml");
    fs::write(&pom, "<project/>").unwrap();
    fs::write(project.join("build.sbt"), "").unwrap();
    let decide = || recognize(&output, project).unwrap().map(|found| found.rule);
    assert_eq!(
        decide(),
        Some(Match::build(
            "use the project's Maven wrapper or mvn package"
        ))
    );

    let cargo_marker = output.join(".rustc_info.json");
    fs::write(&cargo_marker, "{}").unwrap();
    assert_eq!(decide(), None);

    fs::remove_file(cargo_marker).unwrap();
    fs::remove_file(pom).unwrap();
    assert_eq!(decide(), Some(Match::build("sbt compile")));
}

#[test]
fn composer_markers_block_phpunit_fallback_without_a_locked_install() {
    let root = tempdir().unwrap();
    let project = root.path();
    let output = project.join(".phpunit.cache");
    fs::create_dir_all(output.join("composer")).unwrap();
    fs::write(project.join("composer.json"), "{}").unwrap();
    fs::write(project.join("phpunit.xml"), "<phpunit/>").unwrap();
    fs::write(output.join("test-results"), "").unwrap();
    let decide = || recognize(&output, project).unwrap().map(|found| found.rule);
    assert_eq!(decide(), Some(Match::build("rerun the PHPUnit test suite")));

    fs::write(output.join("composer/installed.json"), "{}").unwrap();
    assert_eq!(decide(), None);
}

#[test]
fn rules_accept_signatures_and_reject_near_misses() {
    // Markers are relative to project:/output:. A trailing slash means directory.
    let build_outputs: &[(&str, &[&str])] = &[
        ("target", &["project:Cargo.toml", "output:.rustc_info.json"]),
        ("target", &["project:pom.xml", "output:maven-status/"]),
        ("target", &["project:build.sbt", "output:streams/"]),
        (
            "build",
            &["project:build.gradle.kts", "output:intermediates/"],
        ),
        (
            "build",
            &[
                "project:build.gradle",
                "output:classes/java/main/",
                "output:tmp/compileJava/previous-compilation-data.bin",
            ],
        ),
        (
            "build",
            &["project:CMakeLists.txt", "output:CMakeCache.txt"],
        ),
        ("out", &["project:CMakeLists.txt", "output:CMakeCache.txt"]),
        ("obj", &["project:App.csproj", "output:project.assets.json"]),
        (
            ".build",
            &[
                "project:Package.swift",
                "output:workspace-state.json",
                "output:debug.yaml",
            ],
        ),
    ];
    let dependency_and_cache_outputs: &[(&str, &[&str])] = &[
        (
            "autom4te.cache",
            &["project:configure.ac", "output:requests"],
        ),
        (".build", &["project:Package.swift", "output:build.db"]),
        (
            "node_modules",
            &[
                "project:package.json",
                "project:package-lock.json",
                "output:.package-lock.json",
            ],
        ),
        (
            "node_modules",
            &[
                "project:package.json",
                "project:pnpm-lock.yaml",
                "output:.modules.yaml",
            ],
        ),
        (
            "node_modules",
            &[
                "project:package.json",
                "project:yarn.lock",
                "output:.yarn-integrity",
            ],
        ),
        (
            "vendor",
            &[
                "project:composer.json",
                "project:composer.lock",
                "output:composer/installed.json",
            ],
        ),
        ("vendor", &["project:go.mod", "output:modules.txt"]),
        ("bundle", &["project:Gemfile.lock", "output:ruby/"]),
        (
            ".dart_tool",
            &["project:pubspec.yaml", "output:package_config.json"],
        ),
        (".venv", &["project:uv.lock", "output:pyvenv.cfg"]),
        ("venv", &["project:Pipfile.lock", "output:pyvenv.cfg"]),
        (
            ".pytest_cache",
            &["output:CACHEDIR.TAG", "output:README.md"],
        ),
        ("pkg.Rcheck", &["project:DESCRIPTION", "output:00check.log"]),
    ];

    let cases = build_outputs
        .iter()
        .map(|case| (case, NestedProjectPolicy::Protect))
        .chain(
            dependency_and_cache_outputs
                .iter()
                .map(|case| (case, NestedProjectPolicy::IncludeContents)),
        );
    for ((name, markers), policy) in cases {
        let root = tempdir().unwrap();
        let parent = root.path().join("project");
        let rule_parent = if *name == "bundle" {
            parent.join("vendor")
        } else {
            parent.clone()
        };
        let output = rule_parent.join(name);
        fs::create_dir_all(&output).unwrap();
        let path_for = |marker: &str| {
            let (base, path) = marker.split_once(':').unwrap();
            let root = if base == "project" { &parent } else { &output };
            root.join(path.trim_end_matches('/'))
        };
        for marker in *markers {
            let path = path_for(marker);
            if marker.ends_with('/') {
                fs::create_dir_all(path).unwrap();
            } else {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(
                    path,
                    if marker.ends_with("composer.json") {
                        "{}"
                    } else if marker.ends_with("pom.xml") {
                        "<project><modelVersion>4.0.0</modelVersion></project>"
                    } else if marker.ends_with("CACHEDIR.TAG") {
                        "Signature: 8a477f597d28d172789f06886806bc55\n"
                    } else {
                        ""
                    },
                )
                .unwrap();
            }
        }
        let result = recognize(&output, &rule_parent)
            .unwrap()
            .unwrap_or_else(|| panic!("{name}"));
        assert_eq!(result.rule.nested_projects, policy, "{name}");

        let held = root.path().join("withheld-marker");
        for marker in *markers {
            let path = path_for(marker);
            fs::rename(&path, &held).unwrap();
            assert!(
                recognize(&output, &rule_parent).unwrap().is_none(),
                "{name} without {marker}"
            );
            fs::rename(&held, path).unwrap();
        }
    }

    let root = tempdir().unwrap();
    let parent = root.path().join("project");
    let target = parent.join("target");
    fs::create_dir_all(&target).unwrap();
    fs::write(parent.join("Cargo.toml"), "").unwrap();
    fs::write(target.join(".rustc_info.json"), "").unwrap();
    assert!(
        recognize(&parent.join("release"), &parent)
            .unwrap()
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn evidence_symlinks_and_symlinked_intermediate_components_do_not_match() {
    use std::os::unix::fs::symlink;

    let root = tempdir().unwrap();
    let parent = root.path().join("project");
    let output = parent.join("build");
    let external = root.path().join("external");
    fs::create_dir_all(&output).unwrap();
    fs::create_dir_all(external.join("sources")).unwrap();
    fs::write(parent.join("build.gradle"), "").unwrap();
    fs::write(external.join("sources/marker"), "").unwrap();
    symlink(&external, output.join("generated")).unwrap();
    assert!(recognize(&output, &parent).unwrap().is_none());

    fs::remove_file(output.join("generated")).unwrap();
    fs::write(external.join("marker"), "").unwrap();
    fs::write(parent.join("Cargo.toml"), "").unwrap();
    let target = parent.join("target");
    fs::create_dir_all(&target).unwrap();
    symlink(external.join("marker"), target.join(".rustc_info.json")).unwrap();
    assert!(recognize(&target, &parent).unwrap().is_none());
    fs::create_dir(external.join("deps")).unwrap();
    fs::create_dir(external.join(".fingerprint")).unwrap();
    fs::write(external.join(".cargo-lock"), "").unwrap();
    symlink(&external, target.join("debug")).unwrap();
    assert!(recognize(&target, &parent).unwrap().is_none());
}

#[test]
fn tools_list_exactly_the_names_rules_use() {
    use super::{RULES, TOOLS, ToolFilter, WORKTREE, file::Hint};
    use std::collections::BTreeSet;

    assert!(TOOLS.windows(2).all(|pair| pair[0] < pair[1]), "{TOOLS:?}");
    let used: BTreeSet<&str> = RULES
        .iter()
        .map(|(tool, _)| *tool)
        .chain(Hint::ALL.map(Hint::tool))
        .chain([WORKTREE])
        .collect();
    for tool in &used {
        assert!(
            tool.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "{tool}"
        );
    }
    assert_eq!(used, TOOLS.iter().copied().collect());

    let only = ToolFilter::new(&["cargo".into(), WORKTREE.into()]).unwrap();
    assert!(only.selects("cargo") && only.selects(WORKTREE) && !only.selects("node"));
    assert!(ToolFilter::new(&[]).unwrap().selects("node"));
    assert!(ToolFilter::new(&["jvm".into()]).is_err());
}

#[test]
fn recognized_outputs_carry_their_rule_tool() {
    let root = tempdir().unwrap();
    let project = root.path();
    let output = project.join("target");
    fs::create_dir_all(output.join("streams")).unwrap();
    fs::write(project.join("build.sbt"), "").unwrap();
    let found = recognize(&output, project).unwrap().unwrap();
    assert_eq!(found.tool, "sbt");
}
