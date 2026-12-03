use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn clean(path: &Path) -> String {
    let result = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .args(["clean", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn configured_maven_output_requires_in_scope_manifest_and_preserves_default_target() {
    let tmp = tempdir().unwrap();
    let project = tmp.path().join("project");
    let scan_root = project.join("outputs");
    let artifacts = scan_root.join("artifacts");
    fs::create_dir_all(artifacts.join("maven-status")).unwrap();
    fs::create_dir_all(project.join("target/maven-status")).unwrap();
    fs::write(project.join("pom.xml"),
        "<project><modelVersion>4.0.0</modelVersion><build><directory>outputs/artifacts</directory></build></project>").unwrap();
    let report = clean(&scan_root);
    assert!(report.contains("Deleted 0 outputs"), "{report}");
    assert!(artifacts.join("maven-status").is_dir());

    let report = clean(&project);
    assert!(report.contains("Deleted 1 output"), "{report}");
    assert!(!artifacts.exists());
    assert!(
        project.join("target").exists(),
        "explicit override suppresses stale default"
    );
}

#[test]
fn plugin_build_and_comment_directory_do_not_configure_maven_output() {
    let tmp = tempdir().unwrap();
    let project = tmp.path();
    fs::create_dir_all(project.join("artifacts/maven-status")).unwrap();
    fs::write(project.join("pom.xml"),
        "<project><modelVersion>4.0.0</modelVersion><!-- <build><directory>artifacts</directory></build> --><build><plugins><plugin><configuration><directory>artifacts</directory></configuration></plugin></plugins></build></project>").unwrap();
    let report = clean(project);
    assert!(report.contains("Deleted 0 outputs"), "{report}");
    assert!(project.join("artifacts").exists());
}
