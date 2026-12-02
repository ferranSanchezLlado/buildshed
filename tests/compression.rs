//! CLI coverage for optional large-file compression.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_purgo"))
        .args(args)
        .output()
        .unwrap()
}

fn seeded(path: &Path) -> Vec<u8> {
    // Deterministic, highly compressible data with enough variation to avoid a
    // trivial repeated-byte fixture.
    let bytes = (0..256 * 1024)
        .map(|i| ((i * 31 + i / 257) % 251) as u8)
        .collect::<Vec<_>>();
    fs::write(path, &bytes).unwrap();
    bytes
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn incompressible(path: &Path) {
    let mut state = 0x9e37_79b9_u32;
    let bytes = (0..256 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect::<Vec<_>>();
    fs::write(path, bytes).unwrap();
}

fn ok(output: std::process::Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn codec_available() -> bool {
    Command::new("zstd")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn missing_codec_fails_before_deleting_build_outputs() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    seeded(&root.join("payload"));
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    fs::write(root.join("target/.rustc_info.json"), "{}").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg("clean")
        .arg(root)
        .args(["--large-mib", "0", "--compress-large"])
        .env("PATH", root.join("no-programs"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("zstd"));
    assert!(root.join("target/.rustc_info.json").is_file());
    assert!(root.join("payload").is_file());
}

#[test]
fn compression_levels_and_large_threshold_are_validated() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    seeded(&root.join("payload"));
    assert!(
        run(&["scan", root.to_str().unwrap(), "--compress-large=0"])
            .status
            .success()
    );
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    for level in 1..=10 {
        assert!(
            run(&[
                "scan",
                root.to_str().unwrap(),
                &format!("--compress-large={level}")
            ])
            .status
            .success(),
            "level {level}"
        );
    }
    let bare_flag = run(&["scan", root.to_str().unwrap(), "--compress-large"]);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    assert!(bare_flag.status.success());
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    assert!(!bare_flag.status.success());
    let threshold = run(&[
        "scan",
        root.to_str().unwrap(),
        "--large-mib",
        "1",
        "--compress-large=3",
    ]);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    assert!(threshold.status.success());
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    assert!(!threshold.status.success());
    for level in ["-1", "11"] {
        assert!(
            !run(&[
                "scan",
                root.to_str().unwrap(),
                &format!("--compress-large={level}")
            ])
            .status
            .success()
        );
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
#[test]
fn nonzero_compression_levels_are_explicitly_unsupported_off_linux_and_macos() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    seeded(&root.join("payload"));
    for level in 1..=10 {
        let output = run(&[
            "scan",
            root.to_str().unwrap(),
            &format!("--compress-large={level}"),
        ]);
        assert!(
            !output.status.success(),
            "level {level} unexpectedly worked"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("unsupported"),
            "level {level}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn json_records_compression_candidates_and_summary_count() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    seeded(&root.join("payload"));
    let output = run(&[
        "scan",
        root.to_str().unwrap(),
        "--json",
        "--large-mib",
        "0",
        "--compress-large=3",
    ]);
    let stdout = ok(output);
    let rows = stdout
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert!(
        rows.iter()
            .any(|r| r["type"] == "compress" && r["path"]["text"] == "payload" && r["level"] == 3)
    );
    assert_eq!(rows.last().unwrap()["compression_candidates"], 1);
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn clean_compresses_only_verified_smaller_files_and_keeps_neighbors_safe() {
    if !codec_available() {
        eprintln!("skipping zstd round-trip assertions: zstd unavailable");
        return;
    }
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let source = root.join("payload");
    let original = seeded(&source);
    let report = ok(run(&[
        "clean",
        root.to_str().unwrap(),
        "--large-mib",
        "0",
        "--compress-large=3",
    ]));
    let compressed = root.join("payload.zst");
    assert!(report.contains("Compressed 1"));
    assert!(!source.exists());
    assert_eq!(compressed.parent(), source.parent());
    assert!(fs::metadata(&compressed).unwrap().len() < original.len() as u64);

    let decoded = Command::new("zstd")
        .args(["-d", "-q", "-c"])
        .arg(&compressed)
        .output()
        .unwrap();
    assert!(decoded.status.success());
    assert_eq!(decoded.stdout, original);
}

#[test]
fn clean_without_flag_and_level_zero_do_not_change_files() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let plain = root.join("plain");
    let zero = root.join("zero");
    seeded(&plain);
    seeded(&zero);
    ok(run(&["clean", root.to_str().unwrap(), "--large-mib", "0"]));
    assert!(plain.exists());
    ok(run(&[
        "clean",
        root.to_str().unwrap(),
        "--large-mib",
        "0",
        "--compress-large=0",
    ]));
    assert!(plain.exists() && zero.exists());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn incompressible_files_and_existing_outputs_are_preserved() {
    if !codec_available() {
        eprintln!("skipping incompressible compression assertion: zstd unavailable");
        return;
    }
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let noise = root.join("noise");
    let collision = root.join("collision");
    incompressible(&noise);
    let original = seeded(&collision);
    fs::write(root.join("collision.zst"), b"pre-existing").unwrap();
    ok(run(&[
        "clean",
        root.to_str().unwrap(),
        "--large-mib",
        "0",
        "--compress-large=3",
    ]));
    assert!(noise.exists());
    assert_eq!(fs::read(&collision).unwrap(), original);
    assert_eq!(
        fs::read(root.join("collision.zst")).unwrap(),
        b"pre-existing"
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn keep_marker_protects_files_from_compression() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let payload = root.join("payload");
    seeded(&payload);
    fs::write(root.join(".archive-clean-keep"), "").unwrap();
    ok(run(&[
        "clean",
        root.to_str().unwrap(),
        "--large-mib",
        "0",
        "--compress-large=3",
    ]));
    assert!(payload.exists());
    assert!(!root.join("payload.zst").exists());
}

#[cfg(unix)]
#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn compression_does_not_follow_symlinks_or_compress_hardlinked_or_tracked_files() {
    use std::os::unix::fs::symlink;
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("root");
    fs::create_dir(&root).unwrap();
    let outside = tmp.path().join("outside");
    let linked = root.join("linked");
    seeded(&outside);
    symlink(&outside, &linked).unwrap();
    let hard = root.join("hard");
    seeded(&hard);
    fs::hard_link(&hard, root.join("hard-alias")).unwrap();
    let tracked = root.join("tracked");
    seeded(&tracked);
    assert!(
        Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.join(".gitignore"), "*\n").unwrap();
    assert!(
        Command::new("git")
            .current_dir(&root)
            .args(["add", "-f", "tracked"])
            .status()
            .unwrap()
            .success()
    );
    ok(run(&[
        "clean",
        root.to_str().unwrap(),
        "--large-mib",
        "0",
        "--compress-large=3",
    ]));
    assert!(linked.is_symlink() && outside.exists());
    assert!(hard.exists() && root.join("hard-alias").exists());
    assert!(tracked.exists());
}
