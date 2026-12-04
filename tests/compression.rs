//! CLI coverage for optional large-file compression.

use std::{fs, path::Path};
use tempfile::tempdir;

mod common;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use common::git;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use common::{ok, purgo, scan_json};
use common::{run, run_ok};

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const COMPRESS: &[&str] = &["--large-mib", "0", "--compress-large=3"];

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

#[test]
fn compression_levels_and_large_threshold_are_validated() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    seeded(&root.join("payload"));
    assert!(run("scan", root, &["--compress-large=0"]).status.success());
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    for level in 1..=10 {
        assert!(
            run("scan", root, &[&format!("--compress-large={level}")])
                .status
                .success(),
            "level {level}"
        );
    }
    let bare_flag = run("scan", root, &["--compress-large"]);
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    assert!(bare_flag.status.success());
    let threshold = run("scan", root, &["--large-mib", "1", "--compress-large=3"]);
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    assert!(threshold.status.success());
    for level in ["-1", "11"] {
        assert!(
            !run("scan", root, &[&format!("--compress-large={level}")])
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
    let rows = scan_json(root, COMPRESS);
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
    let report = ok(purgo("clean", root, COMPRESS).env("PATH", ""));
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
    ok(purgo("unpack", &compressed, &[]).env("PATH", ""));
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
    run_ok("clean", root, &["--large-mib", "0"]);
    assert!(plain.exists());
    run_ok("clean", root, &["--large-mib", "0", "--compress-large=0"]);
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
    run_ok("clean", root, COMPRESS);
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
    fs::write(root.join(".purgokeep"), "").unwrap();
    run_ok("clean", root, COMPRESS);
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
    git(&root, &["init", "-q"]);
    fs::write(root.join(".gitignore"), "*\n").unwrap();
    git(&root, &["add", "-f", "tracked"]);
    run_ok("clean", &root, COMPRESS);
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
        run_ok("clean", root, COMPRESS);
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

    run_ok("clean", root, COMPRESS);
    assert!(stream_owner.exists());
    assert_eq!(fs::read(stream).unwrap(), b"preserve this alternate stream");
    assert!(hard.exists() && root.join("hard-link-alias").exists());
    assert!(readonly.exists());
    assert!(!eligible.exists());
    assert!(root.join("eligible-ordinary.zst").exists());
}
