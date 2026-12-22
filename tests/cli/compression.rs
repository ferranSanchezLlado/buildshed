//! Optional large-file compression: eligibility, integrity and preserved files.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::common::git;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use crate::common::{buildshed, jsonl, ok, scan_json};
use crate::common::{run_ok, scan_accepts};
use std::{fs, path::Path};
use tempfile::tempdir;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const COMPRESS: &[&str] = &["--large", "0", "--compress=3"];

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
fn compression_level_must_be_1_to_10() {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    for flags in [
        &["--compress"][..],
        &["--compress=1"],
        &["--compress=10"],
        &["--large", "1MiB", "--compress=3"],
    ] {
        assert!(scan_accepts(flags), "{flags:?}");
    }
    for level in ["-1", "0", "11"] {
        let flag = format!("--compress={level}");
        assert!(!scan_accepts(&[&flag]), "{flag}");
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
    let report = ok(buildshed("clean", root, COMPRESS).env("PATH", ""));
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
    ok(buildshed("unpack", &compressed, &[]).env("PATH", ""));
    assert_eq!(fs::read(&source).unwrap(), original);
    assert!(compressed.is_file());
}

#[test]
fn clean_without_flag_does_not_change_files() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let plain = root.join("plain");
    seeded(&plain);
    let report = run_ok("clean", root, &["--large", "0"]);
    assert!(report.contains("REVIEW") && report.ends_with("Nothing to clean.\n"));
    assert!(plain.exists());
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
    let rows = jsonl(&run_ok("clean", root, &[COMPRESS, &["--json"]].concat()));
    let kept = serde_json::json!({"v": 1, "type": "not_compressed", "path": {"text": "noise"}});
    assert!(rows.contains(&kept), "{rows:?}");
    assert!(noise.exists());
    assert_eq!(fs::read(&collision).unwrap(), original);
    assert_eq!(
        fs::read(root.join("collision.zst")).unwrap(),
        b"pre-existing"
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn reviewed_files_say_why_they_are_not_compressed() {
    use crate::common::{git, write};
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    write(&root.join(".gitignore"), "*.log\ndata*\n");
    let expected = [
        ("tracked", "tracked_files"),
        ("untracked", "not_ignored"),
        ("server.log", "archive_not_ignored"),
        ("data", "archive_name_unavailable"),
        ("data.zst", "already_archived"),
        ("kept/data", "excluded_from_cleanup"),
    ];
    for (name, _) in expected {
        write(&root.join(name), [b'x'; 2048]);
    }
    write(&root.join("kept/.buildshedkeep"), "");
    write(&root.join(".DS_Store"), "small");
    git(root, &["add", "tracked"]);

    let reasons = |flags: &[&str]| {
        let mut flags = flags.to_vec();
        flags.extend(["--large", "1KiB"]);
        let rows = scan_json(root, &flags);
        assert_eq!(rows.iter().filter(|row| row["type"] == "review").count(), 7);
        move |name: &str| {
            let path = Path::new(name).components().collect::<std::path::PathBuf>();
            let row = rows
                .iter()
                .find(|row| row["path"]["text"] == path.to_str().unwrap());
            row.unwrap()["reason"].as_str().unwrap().to_owned()
        }
    };
    let (compress, plain) = (reasons(&["--compress"]), reasons(&[]));
    for (name, reason) in expected {
        assert_eq!(compress(name), reason, "{name}");
        assert_eq!(plain(name), "large_file", "{name}");
    }
    assert_eq!(plain(".DS_Store"), "looks_generated");
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn keep_marker_protects_files_from_compression() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let payload = root.join("payload");
    seeded(&payload);
    fs::write(root.join(".buildshedkeep"), "").unwrap();
    run_ok("clean", root, COMPRESS);
    assert!(payload.exists());
    assert!(!root.join("payload.zst").exists());
}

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

#[test]
#[cfg(unix)]
fn recently_modified_files_are_not_compressed() {
    use crate::common::age;
    let tmp = tempdir().unwrap();
    for (name, days) in [("server.log", 1), ("old.log", 30)] {
        seeded(&tmp.path().join(name));
        age(&tmp.path().join(name), days);
    }
    let flags = ["--large", "0", "--compress", "--older-than=7d"];
    let report = run_ok("clean", tmp.path(), &flags);
    assert!(report.contains("Compressed 1 file"), "{report}");
    assert!(tmp.path().join("server.log").exists());
    assert!(!tmp.path().join("old.log").exists());
}

#[test]
#[cfg(unix)]
fn a_round_trip_keeps_permissions_and_modification_time() {
    use crate::common::age;
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("data.csv");
    seeded(&path);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o664)).unwrap();
    age(&path, 400);
    let facts = |path: &Path| {
        let metadata = fs::metadata(path).unwrap();
        (metadata.permissions().mode(), metadata.modified().unwrap())
    };
    let expected = facts(&path);
    let archive = tmp.path().join("data.csv.zst");
    run_ok("clean", tmp.path(), COMPRESS);
    assert_eq!(facts(&archive), expected);
    run_ok("unpack", &archive, &[]);
    assert_eq!(facts(&path), expected);
}

#[test]
#[cfg(unix)]
fn a_file_whose_archive_cannot_be_named_does_not_stop_the_scan() {
    let tmp = tempdir().unwrap();
    let long = "n".repeat(253);
    for name in [long.as_str(), "short"] {
        seeded(&tmp.path().join(name));
    }
    let report = run_ok("clean", tmp.path(), COMPRESS);
    assert!(report.contains("Compressed 1 file"), "{report}");
    assert!(tmp.path().join(long).exists());
}

#[test]
fn a_file_left_by_a_killed_run_is_listed_whatever_its_size() {
    let tmp = tempdir().unwrap();
    fs::write(tmp.path().join(".buildshed-compress-abc"), "x").unwrap();
    let report = run_ok("clean", tmp.path(), &[]);
    assert!(report.contains("\".buildshed-compress-abc\"  [left by an interrupted run]"));
    assert!(report.ends_with("Nothing to clean.\n"));
}
