//! CACHEDIR.TAG signatures are shared by Python caches and generic review hints.
use std::{fs, process::Command};
use tempfile::tempdir;

fn clean(root: &std::path::Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg("clean")
        .arg("--verbose")
        .arg(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn python_caches_require_valid_tag_and_unknown_tags_are_never_removed() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let project = root.join("project");
    let ruff = project.join(".ruff_cache");
    let generic = project.join("opaque-cache");
    fs::create_dir_all(&ruff).unwrap();
    fs::create_dir_all(&generic).unwrap();
    fs::write(project.join("ruff.toml"), "").unwrap();
    fs::write(ruff.join("CACHEDIR.TAG"), b"Signature: invalid").unwrap();
    fs::write(generic.join("CACHEDIR.TAG"), b"Signature: invalid").unwrap();
    let report = clean(&project);
    assert!(ruff.exists());
    assert!(generic.exists());
    let tag_path = format!(
        "{:?}",
        std::path::Path::new("opaque-cache").join("CACHEDIR.TAG")
    );
    assert!(!report.contains(&tag_path), "{report}");

    fs::write(
        ruff.join("CACHEDIR.TAG"),
        b"Signature: 8a477f597d28d172789f06886806bc55 and arbitrary trailing bytes",
    )
    .unwrap();
    clean(&project);
    assert!(!ruff.exists());
    assert!(generic.exists());
    fs::write(
        generic.join("CACHEDIR.TAG"),
        b"Signature: 8a477f597d28d172789f06886806bc55",
    )
    .unwrap();
    let report = clean(&project);
    assert!(report.contains(&tag_path), "{report}");
    assert!(generic.exists());
}
