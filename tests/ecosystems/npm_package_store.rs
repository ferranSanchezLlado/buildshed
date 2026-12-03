use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha512};
use std::{fs, process::Command};
use tempfile::tempdir;

fn npm(root: &std::path::Path, args: &[&str]) {
    let status = Command::new("npm")
        .args(args)
        .current_dir(root)
        .env("npm_config_update_notifier", "false")
        .status()
        .expect("npm is required for npm cache integration test");
    assert!(status.success(), "npm {args:?} failed");
}

#[test]
fn npm_generated_cache_scans_and_cleans_only_verified_project_local_blob_offline() {
    if Command::new("npm").arg("--version").output().is_err() {
        return;
    }
    let tmp = tempdir().unwrap();
    let project = tmp.path().join("project");
    let package = project.join("fixture-package");
    fs::create_dir_all(&package).unwrap();
    fs::write(project.join(".npmrc"), "cache=./cache\n").unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"fixture-package","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(package.join("index.js"), "module.exports = 42;\n").unwrap();

    // Generate a genuine npm tarball and put it through npm's own cacache writer.
    let packed = Command::new("npm")
        .args(["pack", "--pack-destination"])
        .arg(tmp.path())
        .current_dir(&package)
        .output()
        .unwrap();
    assert!(packed.status.success(), "npm pack failed");
    let tarball = tmp.path().join("fixture-package-1.0.0.tgz");
    npm(
        &project,
        &[
            "cache",
            "add",
            tarball.to_str().unwrap(),
            "--cache",
            project.join("cache").to_str().unwrap(),
        ],
    );

    // Let npm create lockfile structure offline, then supply the registry URL
    // and SRI metadata for the exact bytes just cached.
    fs::write(project.join("package.json"), r#"{"name":"fixture-root","version":"1.0.0","dependencies":{"fixture-package":"file:./fixture-package"}}"#).unwrap();
    npm(
        &project,
        &[
            "install",
            "--package-lock-only",
            "--offline",
            "--ignore-scripts",
        ],
    );
    let archive = fs::read(&tarball).unwrap();
    let integrity = format!("sha512-{}", STANDARD.encode(Sha512::digest(&archive)));
    let lock_path = project.join("package-lock.json");
    let mut lock: serde_json::Value =
        serde_json::from_slice(&fs::read(&lock_path).unwrap()).unwrap();
    let entry = lock["packages"]["node_modules/fixture-package"]
        .as_object_mut()
        .unwrap();
    entry.insert(
        "resolved".into(),
        serde_json::Value::String(
            "https://registry.npmjs.org/fixture-package/-/fixture-package-1.0.0.tgz".into(),
        ),
    );
    entry.insert("integrity".into(), serde_json::Value::String(integrity));
    fs::write(&lock_path, serde_json::to_vec_pretty(&lock).unwrap()).unwrap();

    let cache = project.join("cache/_cacache/content-v2/sha512");
    let digest: String = Sha512::digest(&archive)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let blob = cache.join(format!(
        "{}/{}/{}",
        &digest[..2],
        &digest[2..4],
        &digest[4..]
    ));
    assert!(blob.is_file(), "npm did not write expected cacache blob");
    let bin = env!("CARGO_BIN_EXE_purgo");
    let scan = Command::new(bin)
        .args(["scan", project.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(scan.status.success());
    assert!(
        String::from_utf8_lossy(&scan.stdout).contains("npm install"),
        "{}",
        String::from_utf8_lossy(&scan.stdout)
    );

    let clean = Command::new(bin)
        .args(["clean", project.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        clean.status.success(),
        "{}",
        String::from_utf8_lossy(&clean.stderr)
    );
    assert!(!blob.exists(), "verified cache blob should be removed");

    // With no lockfile authority, the same cache is not eligible.
    npm(
        &project,
        &[
            "cache",
            "add",
            tarball.to_str().unwrap(),
            "--cache",
            project.join("cache").to_str().unwrap(),
        ],
    );
    fs::remove_file(lock_path).unwrap();
    let scan = Command::new(bin)
        .args(["scan", project.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&scan.stdout).contains("npm install"));
    assert!(blob.exists());
}
