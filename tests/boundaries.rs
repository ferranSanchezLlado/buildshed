//! CLI regression tests for filesystem and repository boundaries.

use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

fn scan(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_purgo"));
    cmd.arg("scan").arg(root);
    cmd
}

fn assert_protected(mut cmd: Command) {
    let output = cmd.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("0 candidates")
    );
}

fn cargo_output(root: &Path) {
    fs::create_dir_all(root.join("target")).unwrap();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    fs::write(root.join("target/.rustc_info.json"), "").unwrap();
}

#[test]
fn protects_bare_repositories_and_recovery_data() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    cargo_output(root);
    git(root, &["init", "--bare", "target/archive"]);
    assert_protected(scan(root));
    assert!(
        !scan(&root.join("target/archive/objects"))
            .output()
            .unwrap()
            .status
            .success()
    );

    let recovery = root.join("recovery");
    let slot = recovery.join("0");
    cargo_output(&slot);
    fs::write(recovery.join("archive-clean-recovery.json"), "{}").unwrap();
    assert!(!scan(&slot).output().unwrap().status.success());
}

#[test]
fn clears_git_index_overrides_and_checks_enclosing_indexes() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let nested = root.join("nested");
    cargo_output(&nested);
    git(root, &["init"]);
    git(root, &["add", "nested/target/.rustc_info.json"]);
    git(&nested, &["init"]);
    fs::write(nested.join(".gitignore"), "/target/\n").unwrap();

    let mut cmd = scan(&nested);
    cmd.env("GIT_INDEX_FILE", root.join("missing-index"));
    assert_protected(cmd);
}

#[cfg(unix)]
#[test]
fn dotnet_requires_a_regular_project_file() {
    use std::os::unix::fs::symlink;

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("obj")).unwrap();
    fs::write(root.join("obj/project.assets.json"), "{}").unwrap();
    symlink("obj/project.assets.json", root.join("fake.csproj")).unwrap();
    assert_protected(scan(root));
}
