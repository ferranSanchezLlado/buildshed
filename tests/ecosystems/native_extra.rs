//! CLI coverage for project-local native build state and its boundaries.

use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn purgo(root: &Path, command: &str, flags: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg(command)
        .arg(root)
        .args(flags)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn candidates(root: &Path) -> Vec<String> {
    purgo(root, "scan", &["--json"])
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["type"] == "candidate")
        .map(|row| row["path"]["text"].as_str().unwrap().to_owned())
        .collect()
}

fn write(path: &Path, contents: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn zig_layout(cache: &Path) {
    write(&cache.join("h/904f96a49acd736b7c1bf2ae3d641816.txt"), b"");
    write(
        &cache.join("o/347ac15ee07cd491eb22e38d5aea863e/build"),
        b"runner",
    );
}

#[test]
fn zig_cleans_only_project_local_build_caches() {
    let root = tempdir().unwrap();
    let root = root.path();
    write(&root.join("build.zig"), b"// project");
    zig_layout(&root.join(".zig-cache"));
    zig_layout(&root.join("zig-cache"));
    zig_layout(&root.join("shared/zig-cache"));
    write(&root.join("zig-out/bin/sample"), b"installed binary");

    assert_eq!(candidates(root), [".zig-cache", "zig-cache"]);
    purgo(root, "clean", &[]);
    assert!(!root.join(".zig-cache").exists());
    assert!(!root.join("zig-cache").exists());
    assert!(root.join("shared/zig-cache").is_dir());
    assert!(root.join("zig-out/bin/sample").is_file());
}

#[test]
fn zig_requires_tool_markers_and_protects_mixed_caches_and_nested_projects() {
    let root = tempdir().unwrap();
    let workspace = root.path();
    let cache = workspace.join(".zig-cache");
    write(&workspace.join("build.zig"), b"// project");
    write(&cache.join("h/timestamp"), b"");
    fs::create_dir(cache.join("o")).unwrap();
    assert!(candidates(workspace).is_empty());

    zig_layout(&cache);
    for shared_bucket in ["b", "p"] {
        fs::create_dir(cache.join(shared_bucket)).unwrap();
        assert!(candidates(workspace).is_empty());
        fs::remove_dir(cache.join(shared_bucket)).unwrap();
    }
    let runtime = cache.join("o/48debecdfc23085e67354ae9efdba09b/libcompiler_rt.a");
    write(&runtime, b"runtime");
    assert!(candidates(workspace).is_empty());
    fs::remove_file(runtime).unwrap();
    write(&cache.join("backup/build.zig.zon"), b".{}");
    assert!(candidates(workspace).is_empty());
    assert!(purgo(workspace, "scan", &["--json"]).contains("\"reason\":\"project_manifest\""));
}

fn bazel_layout(base: &Path, workspace: &Path) {
    write(
        &base.join("DO_NOT_BUILD_HERE"),
        workspace.as_os_str().as_encoded_bytes(),
    );
    let output = base.join("execroot/_main/bazel-out");
    write(&output.join("stable-status.txt"), b"");
    write(&output.join("volatile-status.txt"), b"");
    write(&base.join("external/shared.txt"), b"external data");
    write(
        &base.join("action_cache/filename_index_v17.blaze"),
        b"index",
    );
}

#[test]
fn bazel_cleans_local_outputs_without_touching_the_output_base() {
    let root = tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    write(&root.join("MODULE.bazel"), b"");
    let base = root.join(".bazel-output");
    bazel_layout(&base, &root);
    let expected = Path::new(".bazel-output").join("execroot/_main/bazel-out");

    let paths = candidates(&root);
    assert_eq!(
        paths.iter().map(Path::new).collect::<Vec<_>>(),
        [expected.as_path()]
    );
    purgo(&root, "clean", &[]);
    assert!(!root.join(expected).exists());
    assert!(base.join("DO_NOT_BUILD_HERE").is_file());
    assert!(base.join("external/shared.txt").is_file());
    assert!(base.join("action_cache/filename_index_v17.blaze").is_file());
}

#[test]
fn bazel_requires_matching_workspace_scope_and_no_daemon_pid_file() {
    let root = tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    write(&root.join("WORKSPACE.bazel"), b"");
    let base = root.join(".bazel-output");
    bazel_layout(&base, &root.join("another-workspace"));
    assert!(candidates(&root).is_empty());

    bazel_layout(&base, &root);
    assert!(candidates(&base).is_empty());
    write(&base.join("server/server.pid.txt"), b"123");
    assert!(candidates(&root).is_empty());
}

#[cfg(unix)]
#[test]
fn native_rules_do_not_follow_output_or_evidence_links() {
    use std::os::unix::fs::symlink;

    let root = tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let workspace = root.join("workspace");
    write(&workspace.join("REPO.bazel"), b"");
    write(&workspace.join("build.zig"), b"// project");

    let external = root.join("external-bazel");
    bazel_layout(&external, &workspace);
    symlink(
        external.join("execroot/_main/bazel-out"),
        workspace.join("bazel-out"),
    )
    .unwrap();

    let local = workspace.join(".bazel-output");
    bazel_layout(&local, &workspace);
    fs::remove_file(local.join("DO_NOT_BUILD_HERE")).unwrap();
    symlink(
        external.join("DO_NOT_BUILD_HERE"),
        local.join("DO_NOT_BUILD_HERE"),
    )
    .unwrap();

    let external_cache = root.join("external-zig");
    zig_layout(&external_cache);
    let cache = workspace.join(".zig-cache");
    zig_layout(&cache);
    let manifest = "h/904f96a49acd736b7c1bf2ae3d641816.txt";
    fs::remove_file(cache.join(manifest)).unwrap();
    symlink(external_cache.join(manifest), cache.join(manifest)).unwrap();

    purgo(&workspace, "clean", &[]);
    assert!(local.join("execroot/_main/bazel-out").is_dir());
    assert!(external.join("execroot/_main/bazel-out").is_dir());
    assert!(cache.is_dir());
    assert!(external_cache.is_dir());
}
