//! Output directories relocated by the project's own tool configuration.

use crate::common::{
    buildshed, candidate_paths, candidates, cargo_project, jsonl, ok, run_ok, scan_json, write,
};
use std::{fs, path::Path};
use tempfile::tempdir;

/// A target directory that Cargo created, and therefore tagged.
fn cargo_created(output: &Path) {
    write(&output.join(".rustc_info.json"), "{}");
    let tag = "Signature: 8a477f597d28d172789f06886806bc55\n\
        # This file is a cache directory tag created by cargo.\n";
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
fn cargo_target_directories_of_any_name_need_cargos_tag_and_a_package() {
    let temp = tempdir().unwrap();
    let project = temp.path().join("nested/app");
    let other = Path::new("nested/app/target-wasm");
    cargo_created(&temp.path().join(other));
    assert!(candidates(temp.path()).is_empty());
    write(&project.join("Cargo.toml"), "[package]\nname='fixture'\n");
    cargo_created(&project.join("target"));
    let default = Path::new("nested/app/target");
    assert_eq!(candidates(temp.path()), [default, other]);
    let config = "[build]\ntarget-dir='./artifacts'\n";
    write(&project.join(".cargo/config.toml"), config);
    assert_eq!(candidates(temp.path()), [default, other]);
    // Tagged by hand, or by another tool.
    let tag = "Signature: 8a477f597d28d172789f06886806bc55\n# Mine\n";
    write(&project.join("target-wasm/CACHEDIR.TAG"), tag);
    assert_eq!(candidates(temp.path()), [default]);
    cargo_created(&temp.path().join(other));
    let key = "target-wasm/deploy/demo-keypair.json";
    write(&project.join(key), "[1]");
    assert_eq!(candidates(temp.path()), [default]);
}

#[test]
fn a_target_directory_of_its_own_within_target_needs_cargos_tag() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write(&root.join("Cargo.toml"), "[package]\nname='app'\n");
    write(&root.join("target/llvm-cov/html/index.html"), "report");
    let coverage = Path::new("target/llvm-cov-target");
    write(&root.join(coverage).join(".rustc_info.json"), "{}");
    assert!(candidates(root).is_empty());
    cargo_created(&root.join(coverage));
    assert_eq!(candidates(root), [coverage]);
    assert!(run_ok("scan", root, &[]).contains("cargo llvm-cov"));
    // An ordinary build takes all of it.
    write(&root.join("target/.rustc_info.json"), "{}");
    assert_eq!(candidates(root), [Path::new("target")]);
}

/// The same tree must look the same from every shell.
#[test]
fn output_settings_in_the_environment_are_ignored() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    cargo_project(&root.join("rust"));
    write(&root.join("rust/other/.rustc_info.json"), "{}");
    for file in [
        "composer.json",
        "composer.lock",
        "vendor/composer/installed.json",
        "other/composer/installed.json",
    ] {
        write(&root.join("php").join(file), "{}");
    }
    let expected = candidates(root);
    assert_eq!(
        expected,
        [Path::new("rust/target"), Path::new("php/vendor")]
    );
    let rows = ok(buildshed("scan", root, &["--json"])
        .current_dir(root.join("rust"))
        .env("CARGO_TARGET_DIR", "other")
        .env("CARGO_BUILD_TARGET_DIR", "other")
        .env("CARGO_BUILD_BUILD_DIR", "other")
        .env("COMPOSER_VENDOR_DIR", "other"));
    assert_eq!(candidate_paths(&jsonl(&rows)), expected);
}

#[test]
fn split_cargo_builds_clean_only_the_active_intermediate_cache() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write(&root.join("Cargo.toml"), "[package]\nname='app'\n");
    let config = "[build]\nbuild-dir='cache/rust'\ntarget-dir='product'\n";
    write(&root.join(".cargo/config.toml"), config);
    write(&root.join("product/debug/app"), "deliverable");
    for path in ["cache/rust", "target", "product"] {
        let output = root.join(path);
        write(&output.join(".rustc_info.json"), "{}");
        write(&output.join("debug/.cargo-build-lock"), "");
        fs::create_dir_all(output.join("debug/build")).unwrap();
        fs::create_dir_all(output.join("release/incremental")).unwrap();
    }
    // Neither rustc metadata nor markers split across profiles suffice.
    assert!(candidates(root).is_empty());
    fs::create_dir_all(root.join("cache/rust/debug/incremental")).unwrap();
    assert_eq!(candidates(root), [Path::new("cache/rust")]);
    // A cache that also holds the finished binaries is kept whole.
    write(
        &root.join(".cargo/config.toml"),
        "[build]\nbuild-dir='cache/rust'\ntarget-dir='cache/rust/dist'\n",
    );
    assert!(candidates(root).is_empty());
    write(&root.join(".cargo/config.toml"), config);
    ok(&mut buildshed("clean", root, &[]));
    assert!(!root.join("cache/rust").exists());
    assert!(root.join("target").exists());
    assert!(root.join("product/debug/app").exists());
}

#[test]
fn cargo_prefers_the_legacy_config_and_rejects_unknown_settings() {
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
    let hints = scan_json(root, &[]).into_iter();
    let hints = hints.filter(|row| row["hint"] == "cargo build [--release]");
    assert_eq!(
        candidate_paths(&hints.collect::<Vec<_>>()),
        [Path::new("legacy")]
    );
    for invalid in ["include=['more.toml']", "[build]\nbuild-dir=1", "[broken"] {
        write(&config, invalid);
        assert!(candidates(root).is_empty(), "{invalid}");
    }
}
