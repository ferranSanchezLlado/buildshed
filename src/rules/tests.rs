//! Cross-ecosystem fixtures for signatures, near misses, and nested-project policies.

use super::{Match, NestedProjectPolicy, is_project_manifest, recognize};
use std::ffi::OsStr;
use std::{fs, path::Path};
use tempfile::tempdir;

/// What the first rule to claim `output` says of it.
pub(super) fn matched(output: &Path, scope: &Path) -> Option<Match> {
    recognize(output, scope).unwrap().map(|found| found.rule)
}

/// Write `text` to `path`, and create the directories above it.
pub(super) fn write(path: &Path, text: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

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
        "Snakefile",
        "project.godot",
        "ProjectVersion.txt",
        "serverless.yml",
    ] {
        assert!(is_project_manifest(OsStr::new(name)), "{name}");
    }
    for name in ["README.md", "package-lock.json", "project.assets.json"] {
        assert!(!is_project_manifest(OsStr::new(name)), "{name}");
    }
}

/// What a rule takes for a project must also protect that project in the output of
/// another.
#[test]
fn every_manifest_in_the_table_marks_a_project() {
    for (tool, rule) in super::RULES {
        // Node projects have a `package.json`, and Mill copies its manifest to its output.
        if let super::Rule::Entry(entry) = rule
            && !["node", "mill"].contains(tool)
        {
            for manifest in entry.manifests {
                assert!(is_project_manifest(OsStr::new(manifest)), "{manifest}");
            }
        }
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
    let decide = || matched(&output, project);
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
fn sbt_meta_build_target_needs_build_properties_and_a_build_sbt_project() {
    let root = tempdir().unwrap();
    let project = root.path().join("demo");
    let meta = project.join("project");
    let output = meta.join("target");
    fs::create_dir_all(output.join("config-classes")).unwrap();
    fs::create_dir_all(output.join("streams/_global")).unwrap();
    fs::write(meta.join("build.properties"), "sbt.version=1.13.1\n").unwrap();
    fs::write(project.join("build.sbt"), "").unwrap();
    let decide = |scope: &Path| matched(&output, scope);
    assert_eq!(decide(&project), Some(Match::build("sbt compile")));
    // The project's build.sbt is out of scope when scanning only `project/`.
    assert_eq!(decide(&meta), None);

    // Near misses: each piece of evidence withheld in turn.
    let held = root.path().join("held");
    for path in [
        project.join("build.sbt"),
        meta.join("build.properties"),
        output.join("config-classes"),
        output.join("streams"),
    ] {
        fs::rename(&path, &held).unwrap();
        assert_eq!(decide(&project), None, "{}", path.display());
        fs::rename(&held, &path).unwrap();
    }
    // The same contents under a parent not named `project`.
    let other = project.join("meta");
    fs::rename(&meta, &other).unwrap();
    assert_eq!(recognize(&other.join("target"), &project).unwrap(), None);
}

#[test]
fn lake_build_needs_a_lakefile_above_and_leaves_packages() {
    let root = tempdir().unwrap();
    let project = root.path().join("demo");
    let lake = project.join(".lake");
    let output = lake.join("build");
    let lakefile = project.join("lakefile.toml");
    fs::create_dir_all(output.join("lib/lean")).unwrap();
    fs::write(&lakefile, "").unwrap();
    assert_eq!(matched(&output, &project), None);
    fs::create_dir(output.join("ir")).unwrap();
    assert_eq!(matched(&output, &project), Some(Match::build("lake build")));
    // A dependency that only resembles Mathlib, then Mathlib itself; the hint
    // also covers the builds of its packages.
    let manifest = project.join("lake-manifest.json");
    fs::write(&manifest, r#"{"packages":[{"name":"mathlib-extras"}]}"#).unwrap();
    assert_eq!(matched(&output, &project), Some(Match::build("lake build")));
    fs::write(&manifest, r#"{"packages":[{"name":"mathlib"}]}"#).unwrap();
    let package = lake.join("packages/mathlib");
    fs::create_dir_all(package.join(".lake/build/lib")).unwrap();
    fs::create_dir(package.join(".lake/build/ir")).unwrap();
    fs::write(package.join("lakefile.lean"), "").unwrap();
    for output in [&output, &package.join(".lake/build")] {
        let hint = matched(output, &project).unwrap().hint;
        assert!(hint.starts_with("lake exe cache get"), "{hint}");
    }
    fs::remove_dir_all(lake.join("packages")).unwrap();
    // The lakefile is out of scope when scanning only `.lake`.
    assert_eq!(matched(&output, &lake), None);

    let packages = lake.join("packages");
    fs::rename(&output, &packages).unwrap();
    assert_eq!(matched(&packages, &project), None);
    fs::rename(&packages, &output).unwrap();
    fs::remove_file(&lakefile).unwrap();
    assert_eq!(matched(&output, &project), None);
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
    let decide = || matched(&output, project);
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
        // Kotlin 2.4 with Gradle 9 (`gradle init --type kotlin-application`).
        (
            "build",
            &[
                "project:build.gradle.kts",
                "output:classes/kotlin/",
                "output:kotlin/compileKotlin/cacheable/last-build.bin",
                "output:kotlin/compileKotlin/classpath-snapshot/shrunk-classpath-snapshot.bin",
            ],
        ),
        // Kotlin Multiplatform 2.4 with a JVM target.
        (
            "build",
            &[
                "project:build.gradle.kts",
                "output:classes/kotlin/",
                "output:kotlin/compileKotlinJvm/cacheable/last-build.bin",
                "output:kotlin/compileKotlinJvm/classpath-snapshot/shrunk-classpath-snapshot.bin",
            ],
        ),
        // Kotlin 2.5 with Gradle 9.
        (
            "build",
            &[
                "project:build.gradle.kts",
                "output:classes/kotlin/",
                "output:kotlin/compileKotlin/cacheable/last-build.bin",
                "output:kotlin/compileKotlin/cacheable/shrunk-classpath-snapshot.bin",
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
            ".build",
            &[
                "project:Package.swift",
                "output:workspace-state.json",
                "output:manifest.pif",
                "output:out/Intermediates.noindex/XCBuildData/build.db",
            ],
        ),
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
            ".turbo/cache",
            &["project:turbo.json", "output:de1a4d6b8aa29f90.tar.zst"],
        ),
        (
            ".angular/cache",
            &[
                "project:angular.json",
                "output:22.3.2/demo/application/.tsbuildinfo",
            ],
        ),
        (
            "node_modules",
            &[
                "project:deno.json",
                "project:deno.lock",
                "output:.deno/.setup-cache.bin",
            ],
        ),
        // Yarn 4 with `nodeLinker: pnpm`.
        (
            "node_modules",
            &[
                "project:package.json",
                "project:yarn.lock",
                "output:.package-map.json",
                "output:.store/",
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
        (".venv", &["project:pdm.lock", "output:pyvenv.cfg"]),
        (".venv", &["project:pylock.toml", "output:pyvenv.cfg"]),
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
                write(
                    &path,
                    if marker.ends_with("composer.json") {
                        "{}"
                    } else if marker.ends_with("pom.xml") {
                        "<project><modelVersion>4.0.0</modelVersion></project>"
                    } else if marker.ends_with("CACHEDIR.TAG") {
                        "Signature: 8a477f597d28d172789f06886806bc55\n"
                    } else {
                        ""
                    },
                );
            }
        }
        let result = recognize(&output, &rule_parent)
            .unwrap()
            .unwrap_or_else(|| panic!("{name}"));
        assert_eq!(result.rule.nested_projects, policy, "{name}");
        if name.contains('/') {
            // The project is above the scan root.
            let scope = output.parent().unwrap();
            assert!(recognize(&output, scope).unwrap().is_none(), "{name}");
        }

        let held = root.path().join("withheld-marker");
        for marker in *markers {
            let path = path_for(marker);
            fs::rename(&path, &held).unwrap();
            let found = recognize(&output, &rule_parent).unwrap();
            assert!(
                found.is_none_or(|found| found.rule.protection.is_some()),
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
fn every_tool_name_is_plain_and_documented() {
    use super::{ToolFilter, WORKTREE, tools};

    let docs = concat!(env!("CARGO_MANIFEST_DIR"), "/docs");
    let docs: String = ["build-caches.md", "python-caches.md", "web-caches.md"]
        .iter()
        .map(|name| fs::read_to_string(Path::new(docs).join(name)).unwrap())
        .collect();
    for tool in tools() {
        assert!(
            tool.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "{tool}"
        );
        assert!(docs.contains(&format!("`{tool}`")), "undocumented: {tool}");
    }

    let only = ToolFilter::new(&["cargo".into(), WORKTREE.into()]);
    assert!(only.selects("cargo") && only.selects(WORKTREE) && !only.selects("node"));
    assert!(ToolFilter::new(&[]).selects("node"));
}

#[cfg(unix)]
#[test]
fn a_found_name_is_not_read_as_a_pattern() {
    let root = tempdir().unwrap();
    let project = root.path();
    let found = |output: &str| {
        let found = recognize(&project.join(output), project).unwrap();
        found.map(|found| found.tool)
    };
    fs::write(project.join("elm.json"), "").unwrap();
    fs::create_dir_all(project.join("elm-stuff/*")).unwrap();
    assert_eq!(found("elm-stuff"), None);
    for name in ["d.dat", "i.dat", "o.dat"] {
        fs::write(project.join("elm-stuff/*").join(name), "").unwrap();
    }
    assert_eq!(found("elm-stuff"), Some("elm"));

    let cache = project.join("dist-newstyle/cache");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("plan.json"), "").unwrap();
    fs::write(cache.join("compiler"), "").unwrap();
    for manifest in ["*.cabal", "a=b.cabal"] {
        assert_eq!(found("dist-newstyle"), None);
        fs::write(project.join(manifest), "").unwrap();
        assert_eq!(found("dist-newstyle"), Some("cabal"), "{manifest}");
        fs::remove_file(project.join(manifest)).unwrap();
    }
}
