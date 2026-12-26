use crate::common::{buildshed, candidates, clean, ok, run_ok, write};
use std::{fs, path::Path};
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

    // A near miss: the same entry with a wheel that is not a zip archive.
    let wheel = entry.join("sampleproject-4.0.0-py3-none-any.whl");
    let original = fs::read(&wheel).unwrap();
    fs::write(&wheel, b"not a wheel").unwrap();
    assert!(!run_ok("scan", root, &[]).contains("pip can redownload"));
    fs::write(&wheel, original).unwrap();

    assert!(run_ok("scan", root, &[]).contains("pip can redownload"));
    // A project that is the user's home does not own a pip cache found there.
    let as_home = ok(buildshed("scan", root, &[])
        .env("HOME", root)
        .env("USERPROFILE", root));
    assert!(!as_home.contains("pip can redownload"), "{as_home}");
    clean(root);
    assert!(!entry.exists());
    assert!(root.join("pyproject.toml").exists());
    assert!(Path::new("tests/fixtures/pip-wheel.whl").exists());
}

#[test]
fn mypy_and_ruff_sign_their_caches() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let tag = "Signature: 8a477f597d28d172789f06886806bc55";
    write(&root.join(".ruff_cache/CACHEDIR.TAG"), tag);
    write(&root.join(".mypy_cache/CACHEDIR.TAG"), tag);
    assert!(candidates(root).is_empty());
    let text = "# Automatically created by ruff.\n*\n";
    write(&root.join(".ruff_cache/.gitignore"), text);
    let text = "# This file is a cache directory tag automatically created by mypy.";
    write(
        &root.join(".mypy_cache/CACHEDIR.TAG"),
        format!("{tag}\n{text}\n"),
    );
    assert_eq!(candidates(root).len(), 2);
}
