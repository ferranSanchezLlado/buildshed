//! Output directories relocated by tool configuration or environment variables.

use crate::common::{git, ok, purgo, write};
use std::{fs, path::Path};
use tempfile::tempdir;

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
        write(&output.join(".rustc_info.json"), "{}");
    }

    // `purgo` clears `CARGO_TARGET_DIR`; set it back only where a step needs it.
    let clean_with_target_dir = |cwd: &Path, target_dir: Option<&Path>| {
        let mut command = purgo("clean", &root, &[]);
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
    write(&env_output.join(".rustc_info.json"), "{}");
    clean_with_target_dir(&outside, Some(&env_output));
    assert!(
        !env_output.exists(),
        "absolute env path works when cwd is outside project"
    );
    assert!(default.exists());

    let relative_output = project.join("relative-out");
    write(&relative_output.join(".rustc_info.json"), "{}");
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
    ok(purgo("clean", &root, &[])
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
