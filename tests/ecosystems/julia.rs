//! CLI-level fixtures for Julia's project-local precompile cache signature.
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn clean(path: &Path) {
    let result = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .args(["clean", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn add_cache(project: &Path) -> std::path::PathBuf {
    fs::create_dir_all(project).unwrap();
    fs::write(project.join("Project.toml"), "name = \"Example\"\n").unwrap();
    fs::write(
        project.join("Manifest-v1.10.toml"),
        "[[deps.Example]]\nuuid = \"00000000-0000-0000-0000-000000000001\"\n",
    )
    .unwrap();
    let package = project.join(".julia/compiled/v1.10/Example");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("Or1XO_abcde.ji"), julia_header()).unwrap();
    package
}

// Mirrors upstream src/staticdata_utils.c's JI_MAGIC and write_header:
// magic, format, BOM, pointer width, build strings, pkgimage byte and offsets.
// The positive package path and slug were verified against an actual Julia
// 1.10.4-generated cache; keep this small structural fixture self-contained.
fn julia_header() -> Vec<u8> {
    let mut bytes = b"\xfbjli\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&12u16.to_le_bytes());
    bytes.extend_from_slice(&[0xff, 0xfe, 8]);
    bytes.extend_from_slice(
        b"Darwin\0aarch64\x001.10.4\0v1.10.4\x0048d4fd48430af58502699fdf3504b90589df3852\0",
    );
    bytes.push(0);
    bytes.extend_from_slice(&[0; 24]);
    bytes
}

#[test]
fn removes_only_project_local_julia_compiled_cache() {
    let temp = tempdir().unwrap();
    let project = temp.path().join("project");
    let cache = add_cache(&project);

    clean(&project);

    assert!(!cache.exists());
    assert!(project.join("Project.toml").exists());
    assert!(project.join("Manifest-v1.10.toml").exists());
}

#[test]
fn control_byte_fake_and_empty_manifest_are_preserved() {
    let temp = tempdir().unwrap();
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("Project.toml"), "name = \"Example\"\n").unwrap();
    fs::write(project.join("Manifest.toml"), "").unwrap();
    let package = project.join(".julia/compiled/v1.10/Example");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("Or1XO_abcde.ji"), [0, 1, 2, 3, 4]).unwrap();

    clean(&project);

    assert!(package.exists());
}

#[test]
fn global_depot_and_project_outside_scan_scope_are_preserved() {
    let temp = tempdir().unwrap();
    let home = temp.path().join("home");
    let global_project = home.join(".julia/compiled/v1.10/Example");
    fs::create_dir_all(&global_project).unwrap();
    fs::write(home.join("Project.toml"), "name = \"Example\"\n").unwrap();
    fs::write(
        home.join("Manifest-v1.10.toml"),
        "[[deps.Example]]\nuuid = \"00000000-0000-0000-0000-000000000001\"\n",
    )
    .unwrap();
    fs::write(global_project.join("Or1XO_abcde.ji"), julia_header()).unwrap();
    clean_with_home(&home, &home);
    assert!(global_project.exists());

    let project = temp.path().join("owning-project");
    let cache = add_cache(&project);
    // The scan's scope is inside the owning project, not the project itself.
    clean(&project.join(".julia"));
    assert!(cache.exists());
}

#[test]
fn valid_cache_plus_unrelated_user_file_is_preserved() {
    let temp = tempdir().unwrap();
    let project = temp.path().join("project");
    let package = add_cache(&project);
    fs::write(package.join("notes.txt"), "keep this").unwrap();
    fs::write(package.join("Example.dylib"), b"paired image").unwrap();

    clean(&project);

    assert!(package.join("Or1XO_abcde.ji").exists());
    assert!(package.join("notes.txt").exists());
    assert!(package.join("Example.dylib").exists());
}

#[test]
fn mismatched_package_slug_and_other_version_manifest_are_preserved() {
    let temp = tempdir().unwrap();
    let project = temp.path().join("project");
    let package = add_cache(&project);
    fs::rename(
        package.join("Or1XO_abcde.ji"),
        package.join("AAAAA_abcde.ji"),
    )
    .unwrap();
    clean(&project);
    assert!(package.exists());

    let other = temp.path().join("other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("Project.toml"), "name = \"Example\"\n").unwrap();
    fs::write(
        other.join("Manifest-v1.11.toml"),
        "[[deps.Example]]\nuuid = \"00000000-0000-0000-0000-000000000001\"\n",
    )
    .unwrap();
    let other_cache = other.join(".julia/compiled/v1.10/Example");
    fs::create_dir_all(&other_cache).unwrap();
    fs::write(other_cache.join("Or1XO_abcde.ji"), julia_header()).unwrap();
    clean(&other);
    assert!(other_cache.exists());
}

fn clean_with_home(path: &Path, home: &Path) {
    let result = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .args(["clean", path.to_str().unwrap()])
        .env("HOME", home)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
