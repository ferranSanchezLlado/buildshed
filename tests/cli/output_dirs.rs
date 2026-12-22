//! Output directories relocated by tool configuration or environment variables.

use crate::common::{buildshed, candidates, git, ok, write};
use std::{fs, path::Path};
use tempfile::tempdir;

/// A target directory that Cargo created, and therefore tagged.
fn cargo_created(output: &Path) {
    write(&output.join(".rustc_info.json"), "{}");
    let tag = "Signature: 8a477f597d28d172789f06886806bc55\n";
    write(&output.join("CACHEDIR.TAG"), tag);
}

#[test]
fn a_directory_that_existed_before_it_became_cargos_target_stays() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write(&root.join("Cargo.toml"), "[package]\nname='app'\n");
    write(
        &root.join(".cargo/config.toml"),
        "[build]\ntarget-dir='web'\n",
    );
    write(&root.join("web/index.js"), "source");
    write(&root.join("web/.rustc_info.json"), "{}");
    assert!(candidates(root).is_empty());
    cargo_created(&root.join("web"));
    assert_eq!(candidates(root), [Path::new("web")]);
}

#[test]
fn configured_and_environment_cargo_target_dirs_clean_only_the_selected_output() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let project = root.join("nested/app");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&outside).unwrap();
    git(&root, &["init", "-q"]);
    write(
        &project.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\n",
    );
    write(
        &project.join(".cargo/config.toml"),
        "[build]\ntarget-dir='artifacts'\n",
    );
    fs::write(root.join(".gitignore"), "/nested/app/artifacts/\n/nested/app/target/\n/nested/app/env-out/\n/nested/app/relative-out/\n").unwrap();

    let configured = project.join("artifacts");
    let default = project.join("target");
    for output in [&configured, &default] {
        cargo_created(output);
    }

    // `buildshed` clears `CARGO_TARGET_DIR`; set it back only where a step needs it.
    let clean_with_target_dir = |cwd: &Path, target_dir: Option<&Path>| {
        let mut command = buildshed("clean", &root, &[]);
        command.current_dir(cwd);
        if let Some(dir) = target_dir {
            command.env("CARGO_TARGET_DIR", dir);
        }
        ok(&mut command);
    };
    clean_with_target_dir(&outside, None);
    assert!(
        !configured.exists(),
        "static config output should be cleaned"
    );
    assert!(
        default.exists(),
        "configured output suppresses default target"
    );

    let env_output = project.join("env-out");
    cargo_created(&env_output);
    clean_with_target_dir(&outside, Some(&env_output));
    assert!(
        !env_output.exists(),
        "absolute env path works when cwd is outside project"
    );
    assert!(default.exists());

    let relative_output = project.join("relative-out");
    cargo_created(&relative_output);
    clean_with_target_dir(&outside, Some(Path::new("relative-out")));
    assert!(
        relative_output.exists(),
        "relative environment path outside owning project is rejected"
    );
    clean_with_target_dir(&project, Some(Path::new("relative-out")));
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
fn split_cargo_builds_clean_only_the_active_intermediate_cache() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write(&root.join("Cargo.toml"), "[package]\nname='app'\n");
    write(
        &root.join(".cargo/config.toml"),
        "[build]\nbuild-dir='cache/rust'\ntarget-dir='product'\n",
    );
    write(&root.join("product/debug/app"), "deliverable");
    for path in ["cache/rust", "override", "target", "product"] {
        let output = root.join(path);
        write(&output.join(".rustc_info.json"), "{}");
        write(&output.join("debug/.cargo-build-lock"), "");
        fs::create_dir_all(output.join("debug/build")).unwrap();
        fs::create_dir_all(output.join("release/incremental")).unwrap();
    }
    // Neither rustc metadata nor markers split across profiles suffice.
    assert!(candidates(root).is_empty());
    for path in ["cache/rust", "override"] {
        fs::create_dir_all(root.join(path).join("debug/incremental")).unwrap();
    }
    assert_eq!(candidates(root), [Path::new("cache/rust")]);
    // A cache that also holds the finished binaries is kept whole.
    let nested = ok(buildshed("scan", root, &["--only", "cargo"])
        .current_dir(root)
        .env("CARGO_TARGET_DIR", "cache/rust/dist"));
    assert!(nested.contains("0 candidates"), "{nested}");
    ok(buildshed("clean", root, &["--only", "cargo"])
        .current_dir(root)
        .env("CARGO_BUILD_BUILD_DIR", "override"));
    assert!(!root.join("override").exists());
    assert!(root.join("cache/rust").exists());
    ok(&mut buildshed("clean", root, &[]));
    assert!(!root.join("cache/rust").exists());
    assert!(root.join("target").exists());
    assert!(root.join("product/debug/app").exists());
}

#[test]
fn cargo_uses_legacy_config_and_environment_precedence_and_rejects_unknown_settings() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write(&root.join("Cargo.toml"), "[package]\nname='app'\n");
    write(
        &root.join(".cargo/config.toml"),
        "[build]\ntarget-dir='modern'\n",
    );
    let config = root.join(".cargo/config");
    write(&config, "[build]\ntarget-dir='legacy'\n");
    for name in ["legacy", "modern", "target"] {
        cargo_created(&root.join(name));
    }
    assert_eq!(candidates(root), [Path::new("legacy")]);
    ok(buildshed("clean", root, &[])
        .current_dir(root)
        .env("CARGO_BUILD_TARGET_DIR", "modern")
        .env("CARGO_TARGET_DIR", "target"));
    assert!(!root.join("target").exists());
    assert!(root.join("modern").exists());
    ok(buildshed("clean", root, &[])
        .current_dir(root)
        .env("CARGO_BUILD_TARGET_DIR", "modern"));
    assert!(!root.join("modern").exists());
    for invalid in ["include=['more.toml']", "[build]\nbuild-dir=1", "[broken"] {
        write(&config, invalid);
        write(&root.join("target/.rustc_info.json"), "{}");
        assert!(candidates(root).is_empty(), "{invalid}");
    }
}

#[test]
fn composer_vendor_environment_is_resolved_for_each_nearest_project() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    for package in ["one", "nested/two"] {
        let project = root.join(package);
        for file in [
            "composer.json",
            "composer.lock",
            "deps/composer/installed.json",
            "vendor/composer/installed.json",
        ] {
            write(&project.join(file), "{}");
        }
    }
    ok(buildshed("clean", &root, &[])
        .current_dir(outside)
        .env("COMPOSER_VENDOR_DIR", "deps"));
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
