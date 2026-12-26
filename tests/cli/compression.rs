//! Optional large-file compression: eligibility, integrity and preserved files.

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use crate::common::{buildshed, git, jsonl, ok, scan_json};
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
fn incompressible(path: &Path) -> Vec<u8> {
    let mut state = 0x9e37_79b9_u32;
    let bytes = (0..256 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect::<Vec<_>>();
    fs::write(path, &bytes).unwrap();
    bytes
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
    // A missing archive does not keep the others from being unpacked.
    let mut unpack = buildshed("unpack", &root.join("missing.zst"), &[]);
    assert!(!unpack.arg(&compressed).output().unwrap().status.success());
    fs::remove_file(&source).unwrap();
    ok(buildshed("unpack", &compressed, &[]).env("PATH", ""));
    assert_eq!(fs::read(&source).unwrap(), original);
    assert!(compressed.is_file());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn an_archive_reuses_distant_repeats_and_states_its_size() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("payload");
    let noise = incompressible(&path);
    let bytes = [&noise[..], &vec![0; 3 << 20], &noise].concat();
    fs::write(&path, &bytes).unwrap();
    run_ok("clean", tmp.path(), COMPRESS);
    let archive = fs::read(tmp.path().join("payload.zst")).unwrap();
    assert!(archive.len() < noise.len() * 5 / 4, "{}", archive.len());
    let size = zstd::zstd_safe::get_frame_content_size(&archive).unwrap();
    assert_eq!(size, Some(bytes.len() as u64));
    // Without an option to allow a large window.
    assert_eq!(zstd::decode_all(&archive[..]).unwrap(), bytes);
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn a_compressible_part_anywhere_in_a_file_is_noticed() {
    let tmp = tempdir().unwrap();
    let noise = incompressible(&tmp.path().join("small"));
    // Each MiB differs, so that only the zeros save anything.
    let noise = (0..32_u8).flat_map(|i| noise.iter().map(move |&b| b.wrapping_mul(2 * i + 1) ^ i));
    let noise = noise.collect::<Vec<_>>();
    for (name, at) in [("start", 0), ("middle", 3_333_333), ("end", noise.len())] {
        let bytes = [&noise[..at], &vec![0; 700_000], &noise[at..]].concat();
        fs::write(tmp.path().join(name), bytes).unwrap();
    }
    fs::write(tmp.path().join("noise"), &noise).unwrap();
    let report = run_ok("clean", tmp.path(), COMPRESS);
    for name in ["start", "middle", "end"] {
        assert!(
            tmp.path().join(name).with_extension("zst").exists(),
            "{name}: {report}"
        );
    }
    assert!(tmp.path().join("noise").exists());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn hardly_compressible_files_and_existing_outputs_are_preserved() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let noise = root.join("noise");
    let collision = root.join("collision");
    let mut bytes = incompressible(&noise);
    // Compresses by about 3%.
    bytes.resize(bytes.len() + 8 * 1024, 0);
    fs::write(&noise, bytes).unwrap();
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
    use crate::common::write;
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    write(&root.join(".gitignore"), "*.log\n!*.log.*\ndata*\n");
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
#[cfg(unix)]
fn by_default_files_from_1_mib_are_compressed_unless_a_link_points_to_them() {
    use std::os::unix::fs::symlink;
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    for (name, bytes) in [
        ("a.log", 3 << 20),
        ("b.log", 1 << 20),
        ("c.log", 1 << 20),
        ("d.log", 1 << 20),
        ("small.log", (1 << 20) - 1),
        ("linked.log", 1 << 20),
        ("big.log", 50 << 20),
    ] {
        fs::write(root.join(name), vec![b'x'; bytes]).unwrap();
    }
    fs::create_dir(root.join("dir")).unwrap();
    symlink("../linked.log", root.join("dir/latest")).unwrap();
    symlink("dir/latest", root.join("indirect")).unwrap();
    symlink("big.log", root.join("big")).unwrap();
    let report = run_ok("clean", root, &["--compress"]);
    let preview = "\
REVIEW       50.0 MiB  \"big.log\"  [a symbolic link points to it]
COMPRESS      6.0 MiB  4 files like \"a.log\"  [level 3]
0 candidates, 0 B
4 compression candidates, 6.0 MiB
4 grouped (use -v to list)
";
    assert!(report.starts_with(preview), "{report}");
    assert!(report.contains("Compressed 4 files"), "{report}");
    for kept in ["small.log", "dir/latest", "indirect", "big"] {
        assert!(root.join(kept).exists(), "{kept}");
    }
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
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn an_archive_that_git_would_show_is_added_to_the_exclude_file() {
    use crate::common::{bin, linked, repo};
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let (owner, checkout) = (root.join("owner"), root.join("checkout"));
    repo(&owner);
    fs::write(owner.join(".gitignore"), "*.log\n*.bin*\n").unwrap();
    git(&owner, &["add", "."]);
    git(&owner, &["commit", "-m", "ignore"]);
    linked(&owner, &checkout, "topic");
    let exclude = owner.join(".git/info/exclude");
    fs::write(&exclude, "# mine").unwrap();
    #[cfg(target_os = "linux")]
    let odd = "!a [1]*\\?/#b\u{e9}e\u{301} \\.log";
    #[cfg(target_os = "macos")]
    let odd = "!a [1]*\\?/#b \\.log";
    #[cfg(windows)]
    let odd = "!a [1]/#b\u{e9}.log";
    let files = [
        owner.join(odd),
        owner.join("data.bin"),
        checkout.join("x/run.log"),
    ];
    let status = || {
        [&owner, &checkout].map(|dir| git(dir, &["status", "--porcelain", "--untracked-files=all"]))
    };
    let pack = || {
        for file in &files {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            seeded(file);
        }
        let report = run_ok("clean", root, COMPRESS);
        assert!(report.contains("Compressed 3 files"), "{report}");
        assert_eq!(status(), ["", ""]);
        report
    };
    assert!(pack().contains("\n2 archives to add to .git/info/exclude\n"));
    let lines = fs::read_to_string(&exclude).unwrap();
    assert!(lines.starts_with("# mine\n") && lines.contains("\n/x/run.log.zst\n"));
    assert_eq!(
        lines.lines().filter(|line| line.contains(".zst")).count(),
        2
    );
    // They match nothing else.
    fs::create_dir_all(owner.join("y/x")).unwrap();
    fs::write(owner.join("y/x/run.log.zst"), "").unwrap();
    assert_eq!(status()[0], "?? y/x/run.log.zst\n");
    fs::remove_file(owner.join("y/x/run.log.zst")).unwrap();

    ok(bin().args(["restore", "--yes"]).arg(root));
    assert!(files.iter().all(|file| file.exists()));
    // The lines are still there, so they are not written again.
    assert!(!pack().contains("info/exclude"));
    assert_eq!(fs::read_to_string(&exclude).unwrap(), lines);

    // Git composes `e\u{301}` there, so a line with it would match nothing.
    #[cfg(target_os = "macos")]
    {
        seeded(&owner.join("e\u{301}.log"));
        run_ok("clean", root, COMPRESS);
        assert_eq!(status()[0], "");
    }
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn a_linked_exclude_file_is_not_changed_and_keeps_the_source() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("root");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q"]);
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    seeded(&root.join("a.log"));
    let (info, outside) = (root.join(".git/info"), tmp.path().join("outside"));
    let exclude = info.join("exclude");
    fs::rename(&exclude, &outside).unwrap();
    let before = fs::read(&outside).unwrap();
    let kept = |outside: &Path| {
        let report = run_ok("clean", &root, COMPRESS);
        assert!(report.contains("NOT COMPRESSED  \"a.log\""), "{report}");
        assert!(root.join("a.log").exists() && !root.join("a.log.zst").exists());
        assert_eq!(fs::read(outside).unwrap(), before);
    };
    fs::hard_link(&outside, &exclude).unwrap();
    kept(&outside);
    fs::remove_file(&exclude).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside, &exclude).unwrap();
        kept(&outside);
        fs::remove_file(&exclude).unwrap();
        // The directory itself is a link.
        let elsewhere = tmp.path().join("info");
        fs::rename(&info, &elsewhere).unwrap();
        fs::copy(&outside, elsewhere.join("exclude")).unwrap();
        symlink(&elsewhere, &info).unwrap();
        kept(&elsewhere.join("exclude"));
        fs::remove_file(&info).unwrap();
        fs::create_dir(&info).unwrap();
    }
    // The repository is another's, which knows nothing of this directory.
    let theirs = tmp.path().join("theirs");
    fs::copy(&outside, &exclude).unwrap();
    fs::rename(root.join(".git"), &theirs).unwrap();
    fs::write(root.join(".git"), "gitdir: ../theirs").unwrap();
    kept(&theirs.join("info/exclude"));
    // It does once it names it, as that of a submodule.
    git(&root, &["config", "core.worktree", "../root"]);
    // An absent file is created.
    let exclude = theirs.join("info/exclude");
    fs::remove_file(&exclude).unwrap();
    run_ok("clean", &root, COMPRESS);
    assert!(root.join("a.log.zst").exists() && exclude.exists());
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
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_round_trip_keeps_permissions_times_and_extended_attributes() {
    use crate::common::{age, bin};
    use rustix::fs::{XattrFlags, getxattr, setxattr};
    use std::os::unix::fs::PermissionsExt;
    #[cfg(target_os = "macos")]
    let names = [
        "com.apple.quarantine",
        "com.apple.metadata:kMDItemWhereFroms",
        "com.apple.ResourceFork",
        "user.empty",
    ];
    #[cfg(target_os = "linux")]
    let names = ["user.origin", "user.empty"];
    let value = |name: &str| match name {
        "user.empty" => Vec::new(),
        "com.apple.quarantine" => b"0081;5f000000;Safari;".to_vec(),
        _ => b"\0value\n".repeat(300),
    };
    let tmp = tempdir().unwrap();
    let modes = [0o644, 0o664, 0o444, 0o755, 0o400];
    let files = modes.map(|mode| tmp.path().join(format!("{mode:o}.csv")));
    for (path, mode) in files.iter().zip(modes) {
        seeded(path);
        for name in names {
            setxattr(path, name, &value(name), XattrFlags::empty()).unwrap();
        }
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        age(path, 400);
    }
    let facts = |path: &Path| {
        let metadata = fs::metadata(path).unwrap();
        let attributes = names.map(|name| {
            let mut value = vec![0; 4096];
            let length = getxattr(path, name, &mut value[..]).unwrap();
            value.truncate(length);
            value
        });
        assert_eq!(attributes, names.map(value));
        (
            metadata.permissions().mode(),
            metadata.modified().unwrap(),
            attributes,
        )
    };
    let archives = files
        .each_ref()
        .map(|path| path.with_added_extension("zst"));
    let expected = files.each_ref().map(|path| facts(path));
    run_ok("clean", tmp.path(), COMPRESS);
    assert!(files.iter().all(|path| !path.exists()));
    assert_eq!(archives.each_ref().map(|path| facts(path)), expected);
    ok(bin().args(["restore", "--yes"]).arg(tmp.path()));
    assert!(archives.iter().all(|path| !path.exists()));
    assert_eq!(files.each_ref().map(|path| facts(path)), expected);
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
