//! CLI coverage for optional large-file compression.

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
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

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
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
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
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
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    assert!(bare_flag.status.success());
    let threshold = run(&[
        "scan",
        root.to_str().unwrap(),
        "--large-mib",
        "1",
        "--compress-large=3",
    ]);
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    assert!(threshold.status.success());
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

#[test]
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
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
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn clean_compresses_only_verified_smaller_files_and_keeps_neighbors_safe() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let source = root.join("payload");
    let original = seeded(&source);
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .args([
            "clean",
            root.to_str().unwrap(),
            "--large-mib",
            "0",
            "--compress-large=3",
        ])
        .env("PATH", "")
        .output()
        .unwrap();
    let report = ok(output);
    let compressed = root.join("payload.zst");
    assert!(report.contains("Compressed 1"));
    assert!(!source.exists());
    assert_eq!(compressed.parent(), source.parent());
    assert!(fs::metadata(&compressed).unwrap().len() < original.len() as u64);

    assert_eq!(
        &fs::read(&compressed).unwrap()[..4],
        &[0x28, 0xb5, 0x2f, 0xfd]
    );
    assert_eq!(
        zstd::stream::decode_all(fs::File::open(&compressed).unwrap()).unwrap(),
        original
    );
    ok(Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg("unpack")
        .arg(&compressed)
        .env("PATH", "")
        .output()
        .unwrap());
    assert_eq!(fs::read(&source).unwrap(), original);
    assert!(compressed.is_file());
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
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn incompressible_files_and_existing_outputs_are_preserved() {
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
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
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

#[cfg(target_os = "windows")]
#[test]
fn windows_compression_preserves_streams_hard_links_and_readonly_files() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let stream_owner = root.join("stream-owner");
    seeded(&stream_owner);
    let stream = std::path::PathBuf::from(format!("{}:metadata", stream_owner.display()));
    if fs::write(&stream, b"preserve this alternate stream").is_err() {
        // Some filesystems (notably non-NTFS temp volumes) do not support ADS.
        // The source must still be retained when stream metadata cannot be queried.
        ok(run(&[
            "clean",
            root.to_str().unwrap(),
            "--large-mib",
            "0",
            "--compress-large=3",
        ]));
        assert!(stream_owner.exists());
        return;
    }

    let hard = root.join("hard-linked");
    seeded(&hard);
    fs::hard_link(&hard, root.join("hard-link-alias")).unwrap();
    let readonly = root.join("readonly");
    seeded(&readonly);
    let mut permissions = fs::metadata(&readonly).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&readonly, permissions).unwrap();
    let eligible = root.join("eligible-ordinary");
    seeded(&eligible);

    ok(run(&[
        "clean",
        root.to_str().unwrap(),
        "--large-mib",
        "0",
        "--compress-large=3",
    ]));
    assert!(stream_owner.exists());
    assert_eq!(fs::read(stream).unwrap(), b"preserve this alternate stream");
    assert!(hard.exists() && root.join("hard-link-alias").exists());
    assert!(readonly.exists());
    assert!(!eligible.exists());
    assert!(root.join("eligible-ordinary.zst").exists());
}
