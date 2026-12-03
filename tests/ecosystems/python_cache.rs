use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

#[test]
fn cli_scans_and_removes_only_real_pip_cache_entry() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("pyproject.toml"), "[project]\n").unwrap();
    let entry =
        root.join(".cache/pip/wheels/22/0a/38/b92bbb8e8f66d174bbe011bdb9090e7fa96534e3db244c4919");
    fs::create_dir_all(&entry).unwrap();
    fs::copy(
        "tests/fixtures/pip-wheel.whl",
        entry.join("sampleproject-4.0.0-py3-none-any.whl"),
    )
    .unwrap();
    fs::copy("tests/fixtures/pip-origin.json", entry.join("origin.json")).unwrap();
    let scan = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .args(["scan", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        scan.status.success(),
        "{}",
        String::from_utf8_lossy(&scan.stderr)
    );
    assert!(String::from_utf8_lossy(&scan.stdout).contains("pip can redownload"));
    let clean = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .args(["clean", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        clean.status.success(),
        "{}",
        String::from_utf8_lossy(&clean.stderr)
    );
    assert!(!entry.exists());
    assert!(root.join("pyproject.toml").exists());
    assert!(Path::new("tests/fixtures/pip-wheel.whl").exists());
}
