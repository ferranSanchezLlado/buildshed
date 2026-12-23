use crate::common::{candidates, clean, write};
use std::{fs, path::Path};
use tempfile::tempdir;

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
    assert!(report.contains("Nothing to clean."), "{report}");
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
    assert!(report.contains("Nothing to clean."), "{report}");
    assert!(project.join("artifacts").exists());
}

#[test]
fn a_packaged_maven_project_needs_no_compiler_status() {
    let tmp = tempdir().unwrap();
    let project = tmp.path();
    let pom = "<project><artifactId>jsoup</artifactId><dependencies><dependency>\
               <artifactId>other</artifactId></dependency></dependencies></project>";
    write(&project.join("pom.xml"), pom);
    let jar = project.join("target/maven-archiver/pom.properties");
    write(&jar, "artifactId=other\ngroupId=org.jsoup\n");
    assert!(candidates(project).is_empty());
    write(&jar, "artifactId=jsoup\ngroupId=org.jsoup\n");
    assert_eq!(candidates(project), [Path::new("target")]);
}

#[test]
fn gradle_build_files_of_any_name_need_settings_above() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    write(&root.join("api/api.gradle.kts"), "");
    fs::create_dir_all(root.join("api/build/generated/sources")).unwrap();
    // Scripts that other builds include.
    write(&root.join("gradle/build/notes.txt"), "");
    write(&root.join("gradle/java.gradle"), "");
    assert!(candidates(root).is_empty());
    write(&root.join("settings.gradle.kts"), "");
    assert_eq!(candidates(root), [Path::new("api/build")]);
}

#[test]
fn sbt_subprojects_belong_to_the_build_above() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    write(&root.join("build.sbt"), "");
    write(&root.join("project/build.properties"), "sbt.version=1.13.1");
    let target = root.join("jvm/target");
    fs::create_dir_all(target.join("streams/_global")).unwrap();
    assert!(candidates(root).is_empty());
    write(&target.join("scala-2.12/zinc/inc_compile_2.12.zip"), "");
    assert_eq!(candidates(root), [Path::new("jvm/target")]);
    assert!(candidates(&root.join("jvm")).is_empty());
}
