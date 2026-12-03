use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

fn candidates(root: &Path) -> Vec<PathBuf> {
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg("scan")
        .arg(root)
        .arg("--json")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["type"] == "candidate")
        .map(|row| PathBuf::from(row["path"]["text"].as_str().unwrap()))
        .collect()
}

fn write(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "").unwrap();
}

#[test]
fn xcode_requires_generated_markers_and_project_inside_scope() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let project = root.join("App.xcodeproj");
    let output = root.join("DerivedData/Build/Intermediates.noindex/XCBuildData");
    write(&project.join("project.pbxproj"));
    write(&output.join("build.db"));
    write(&output.join("target-123.xcbuilddata/manifest.json"));
    assert_eq!(candidates(root), [output.strip_prefix(root).unwrap()]);
    assert!(candidates(&output).is_empty());
    fs::remove_file(output.join("target-123.xcbuilddata/manifest.json")).unwrap();
    assert!(candidates(root).is_empty());
}

#[test]
fn msbuild_tlog_requires_both_cl_logs_and_project_inside_scope() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let project = root.join("App.vcxproj");
    let output = root.join("obj/Debug/App.tlog");
    write(&project);
    write(&output.join("CL.read.1.tlog"));
    write(&output.join("CL.write.1.tlog"));
    assert_eq!(candidates(root), [output.strip_prefix(root).unwrap()]);
    fs::remove_file(output.join("CL.write.1.tlog")).unwrap();
    assert!(candidates(root).is_empty());
}

#[cfg(unix)]
#[test]
fn symlinked_signature_evidence_is_rejected() {
    use std::os::unix::fs::symlink;
    let temp = tempdir().unwrap();
    let root = temp.path();
    let output = root.join("obj/Debug/App.tlog");
    fs::create_dir_all(root.join("elsewhere")).unwrap();
    write(&root.join("App.vcxproj"));
    write(&root.join("elsewhere/read.tlog"));
    write(&output.join("CL.write.1.tlog"));
    symlink(
        root.join("elsewhere/read.tlog"),
        output.join("CL.read.1.tlog"),
    )
    .unwrap();
    assert!(candidates(root).is_empty());
}
