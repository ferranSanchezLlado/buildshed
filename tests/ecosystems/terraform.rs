use std::{fs, path::Path, process::Command};

use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use tempfile::tempdir;

fn h1(path: &Path) -> String {
    let bytes = fs::read(path.join("terraform-provider-null_v3.2.2")).unwrap();
    let file_hash = format!("{:x}", Sha256::digest(bytes));
    let dir_hash = Sha256::digest(format!("{file_hash}  terraform-provider-null_v3.2.2\n"));
    format!("h1:{}", STANDARD.encode(dir_hash))
}

fn fixture(root: &Path, address: &str) -> std::path::PathBuf {
    let install =
        root.join(".terraform/providers/registry.terraform.io/hashicorp/null/3.2.2/darwin_arm64");
    fs::create_dir_all(&install).unwrap();
    fs::write(root.join("main.tf"), "terraform {}").unwrap();
    fs::write(root.join(".terraform/state"), "keep state").unwrap();
    fs::write(
        install.join("terraform-provider-null_v3.2.2"),
        b"small known fixture",
    )
    .unwrap();
    let digest = h1(&install);
    fs::write(
        root.join(".terraform.lock.hcl"),
        format!(
            "provider \"{address}\" {{\n  version = \"3.2.2\"\n  hashes = [\n    \"{digest}\",\n  ]\n}}\n"
        ),
    )
    .unwrap();
    install
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_purgo"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn scan_and_clean_remove_only_a_verified_platform_package() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let install = fixture(root, "registry.terraform.io/hashicorp/null");
    let scan = run(&["scan", root.to_str().unwrap()]);
    assert!(scan.status.success());
    assert!(String::from_utf8_lossy(&scan.stdout).contains("terraform init or tofu init"));

    let clean = run(&["clean", root.to_str().unwrap()]);
    assert!(clean.status.success());
    assert!(!install.exists());
    assert_eq!(
        fs::read(root.join(".terraform/state")).unwrap(),
        b"keep state"
    );
}

#[test]
fn altered_or_unrelated_lock_entry_does_not_authorize_cleanup() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let install = fixture(root, "registry.terraform.io/hashicorp/random");
    let scan = run(&["scan", root.to_str().unwrap()]);
    assert!(scan.status.success());
    assert!(!String::from_utf8_lossy(&scan.stdout).contains("terraform init or tofu init"));

    fs::write(root.join(".terraform.lock.hcl"), format!(
        "provider \"registry.terraform.io/hashicorp/null\" {{\n  version = \"3.2.2\"\n  hashes = [\"{}\"]\n}}\n",
        h1(&install)
    )).unwrap();
    fs::write(install.join("terraform-provider-null_v3.2.2"), "tampered").unwrap();
    let clean = run(&["clean", root.to_str().unwrap()]);
    assert!(clean.status.success());
    assert!(install.exists());
    assert_eq!(
        fs::read(root.join(".terraform/state")).unwrap(),
        b"keep state"
    );
}
