//! Toolchains in a project, never those that the user installed for all projects.
use crate::common::{buildshed, candidates, clean, git, ok, write};
use std::{fs, path::Path};
use tempfile::tempdir;

const RUST: &str = "toolchains/1.90.0-aarch64-unknown-linux-gnu";
const LEAN: &str = "toolchains/leanprover--lean4---v4.9.0-rc1";
const GRADLE: &str = "wrapper/dists/gradle-8.14.3-bin/cv11ve7ro1n3o1j4so8xd9n66";

fn rust(dir: &Path, version: &str) {
    write(&dir.join("../../settings.toml"), "version = \"12\"\n");
    write(
        &dir.join("lib/rustlib/multirust-channel-manifest.toml"),
        format!(
            "manifest-version = \"2\"\n\n[pkg.rust]\nversion = \"{version} (1159e78c4 2025-09-14)\"\n"
        ),
    );
}

fn lean(dir: &Path) {
    write(&dir.join("../../settings.toml"), "version = \"12\"\n");
    write(
        &dir.join("include/lean/version.h"),
        "#pragma once\n#define LEAN_VERSION_MAJOR 4\n#define LEAN_VERSION_MINOR 9\n\
         #define LEAN_VERSION_PATCH 0\n#define LEAN_VERSION_IS_RELEASE 1\n\n\
         #define LEAN_SPECIAL_VERSION_DESC \"rc1\"\n",
    );
}

fn gradle(dir: &Path) {
    write(&dir.join("gradle-8.14.3-bin.zip.ok"), "");
    write(&dir.join("gradle-8.14.3/init.d/readme.txt"), "");
}

/// A project of all three tools, with one release of each and their settings.
fn project(root: &Path) {
    for manifest in [
        "Cargo.toml",
        "lean-toolchain",
        "gradle/wrapper/gradle-wrapper.properties",
        ".gradle/gradle.properties",
    ] {
        write(&root.join(manifest), "");
    }
    fs::create_dir_all(root.join(".tools/rustup/toolchains/x")).unwrap();
    rust(&root.join(".tools/rustup").join(RUST), "1.90.0");
    fs::create_dir_all(root.join(".elan/toolchains/x")).unwrap();
    lean(&root.join(".elan").join(LEAN));
    gradle(&root.join(".gradle").join(GRADLE));
}

#[test]
fn exact_releases_in_a_project_go_and_everything_beside_them_stays() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    project(root);
    // Floating, custom and mislabelled toolchains.
    let rustup = root.join(".tools/rustup/toolchains");
    rust(&rustup.join("stable-aarch64-unknown-linux-gnu"), "1.90.0");
    rust(&rustup.join("1.90-aarch64-unknown-linux-gnu"), "1.90.0");
    rust(&rustup.join("1.89.0-aarch64-unknown-linux-gnu"), "1.90.0");
    lean(&root.join(".elan/toolchains/leanprover--lean4---v4.9.0"));
    // The same release from another address.
    gradle(&root.join(".gradle/wrapper/dists/gradle-8.14.3-bin/9wq0lxuu6s34cbyzpk6nxqdwt"));
    let mut found = candidates(root);
    found.sort();
    assert_eq!(
        found,
        [
            Path::new(".elan").join(LEAN),
            Path::new(".gradle").join(GRADLE),
            Path::new(".tools/rustup").join(RUST),
        ]
    );

    let init = root
        .join(".gradle")
        .join(GRADLE)
        .join("gradle-8.14.3/init.d/company.gradle");
    write(&init, "");
    clean(root);
    assert!(init.exists());
    assert!(!root.join(".elan").join(LEAN).exists());
    assert!(root.join(".elan/settings.toml").exists());
    assert_eq!(fs::read_dir(rustup).unwrap().count(), 4);
}

#[test]
fn toolchains_of_the_user_stay_even_beside_a_project_file() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    project(root);
    let report = ok(buildshed("scan", root, &["-v"])
        .env("HOME", root)
        .env("USERPROFILE", root));
    assert!(report.contains("0 candidates"), "{report}");
    assert_eq!(
        report.matches("[globally installed tools").count(),
        3,
        "{report}"
    );
    // Root or another user scans it.
    write(&root.join(".profile"), "");
    assert!(candidates(root).is_empty());
    fs::remove_file(root.join(".profile")).unwrap();
    // Without a project in scope, or far below one.
    assert!(candidates(&root.join(".tools")).is_empty());
    let shared = root.join("a/b/rustup");
    fs::create_dir_all(shared.join("toolchains/x")).unwrap();
    rust(&shared.join(RUST), "1.90.0");
    assert_eq!(candidates(root).len(), 3);
}

#[test]
fn vscode_downloads_go_without_the_user_data_beside_or_in_them() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let tests = root.join(".vscode-test");
    for build in ["1.96.0", "1.151.1", "insiders", "1.90.0"] {
        write(
            &tests.join(format!("vscode-linux-x64-{build}/is-complete")),
            "",
        );
    }
    write(&tests.join("vscode-linux-x64-1.95.0/code"), "");
    write(
        &tests.join("vscode-linux-x64-1.90.0/data/user-data/settings.json"),
        "",
    );
    write(&tests.join("user-data/User/settings.json"), "");
    write(&root.join("package.json"), "{}");
    assert!(candidates(root).is_empty());
    let manifest = r#"{"devDependencies":{"@vscode/test-electron":"^2.5.2"}}"#;
    write(&root.join("package.json"), manifest);
    clean(root);
    assert!(!tests.join("vscode-linux-x64-1.96.0").exists());
    assert!(!tests.join("vscode-linux-x64-1.151.1").exists());
    assert_eq!(fs::read_dir(tests).unwrap().count(), 4);
}

/// What Go links into a program for Linux, as far as its build record goes.
fn go_program(package: &str, version: &str) -> Vec<u8> {
    let modules = format!("path\t{package}\nmod\texample.org/app\t{version}\n");
    let modules = [&[0; 16], modules.as_bytes(), &[0; 16]].concat();
    let length = [
        modules.len() as u8 & 0x7f | 0x80,
        (modules.len() >> 7) as u8,
    ];
    let record = [
        b"\xff Go buildinf:\x08\x02",
        &[0; 16][..],
        b"\x06go1.24",
        &length,
        &modules,
    ]
    .concat();
    let mut program = vec![0; (1 << 20) + 1];
    let mut put = |at: usize, bytes: &[u8]| program[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, b"\x7fELF\x02\x01");
    // Two sections, from byte 64: the record, and the names of both.
    put(0x28, &[64]);
    put(0x3c, &[2]);
    put(0x3e, &[1]);
    put(64, &[1]);
    put(64 + 0x18, &1024_u64.to_le_bytes());
    put(128 + 0x18, &512_u64.to_le_bytes());
    put(512, b"\0.go.buildinfo\0");
    put(1024, &record);
    program
}

#[test]
fn a_go_program_goes_only_from_the_module_that_builds_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    git(root, &["init"]);
    write(&root.join(".gitignore"), "*\n");
    write(&root.join("go.mod"), "module example.org/app\n");
    for source in ["main.go", "cmd/tool/main.go", "lib/lib_test.go"] {
        write(&root.join(source), "");
    }
    let local = "(devel)\t";
    for (file, package, version) in [
        ("app", "example.org/app", local),
        ("bin/tool", "example.org/app/cmd/tool", local),
        ("lib.test", "example.org/app/lib.test", local),
        // No source for it, a module that was downloaded, one of another, and a release.
        ("gone", "example.org/app/cmd/gone", local),
        ("tool.test", "example.org/app/cmd/tool.test", local),
        ("installed", "example.org/app", "v1.2.0\th1:x"),
        ("other", "example.org/other", local),
        ("dist/app", "example.org/app", local),
    ] {
        write(&root.join(file), go_program(package, version));
    }
    let mut found = candidates(root);
    found.sort();
    assert_eq!(found, ["app", "bin/tool", "lib.test"].map(Path::new));
    fs::remove_dir_all(root.join(".git")).unwrap();
    assert!(candidates(root).is_empty());
}
