//! Packing loose Git objects with `--compress`.
#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]

use crate::common::{
    ANY_AGE, DEFAULT_AGE, buildshed, git, jsonl, linked, partial_clone, repo, run, run_ok,
    set_modified, write,
};
use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    time::{Duration, SystemTime},
};
use tempfile::tempdir;

/// Give the repository at `root` over 1 MiB of loose blobs that differ only in one byte,
/// and nothing refers to. Returns the name of the last.
fn loosen(root: &Path) -> String {
    let mut state = 1_u32;
    let mut bytes: Vec<u8> = (0..300 << 10)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect();
    let blob = root.join(".git/blob");
    let mut name = String::new();
    for i in 0..5 {
        bytes[1000] = i;
        fs::write(&blob, &bytes).unwrap();
        name = git(root, &["hash-object", "-w", "--no-filters", ".git/blob"]);
    }
    fs::remove_file(blob).unwrap();
    name.trim().to_owned()
}

/// Every object that Git finds from `root`, and all that refers to one.
fn state(root: &Path) -> String {
    let objects = ["cat-file", "--batch-all-objects", "--batch-check"];
    [
        &objects[..],
        &["for-each-ref"],
        &["reflog", "--all"],
        &["status", "--porcelain"],
    ]
    .map(|args| git(root, args))
    .concat()
}

fn loose(root: &Path) -> bool {
    !git(root, &["count-objects"]).starts_with("0 objects")
}

#[test]
fn packing_keeps_every_object_and_touches_no_pack() {
    let tmp = tempdir().unwrap();
    let main = tmp.path().join("main");
    repo(&main);
    // A pack that must stay, and one object that is in it and loose, too.
    git(&main, &["repack", "-d", "-q"]);
    let packs = main.join(".git/objects/pack");
    let pack = fs::read_dir(&packs).unwrap().next().unwrap().unwrap();
    let keep = pack.path().with_extension("keep");
    fs::write(&keep, "").unwrap();
    let change = |dir: &Path, text: &str| {
        fs::write(dir.join("tracked"), text).unwrap();
        git(dir, &["add", "tracked"]);
    };
    for text in ["dropped", "stashed"] {
        change(&main, text);
        git(&main, &["stash"]);
    }
    git(&main, &["stash", "drop", "stash@{1}"]);
    change(&main, "reset");
    git(&main, &["commit", "-m", "reset"]);
    git(&main, &["reset", "--hard", "HEAD~"]);
    let worktree = tmp.path().join("worktree");
    linked(&main, &worktree, "topic");
    change(&worktree, "staged in the worktree");
    loosen(&main);
    // It has none of the objects above, and `main` none of its own.
    let clone = tmp.path().join("clone");
    git(
        tmp.path(),
        &["clone", "--shared", "--no-checkout", "main", "clone"],
    );
    write(&clone.join("new"), "only in the clone");
    git(&clone, &["add", "new"]);

    let all = || [&main, &worktree, &clone].map(|dir| state(dir));
    let before = all();
    let preview = run_ok("scan", tmp.path(), &["--compress"]);
    assert_eq!(preview.matches("PACK  ").count(), 1);
    assert!(!run_ok("scan", tmp.path(), &[]).contains("PACK"));

    let rows = jsonl(&run_ok("clean", tmp.path(), &["--compress", "--json"]));
    let path = Path::new("main").join(".git");
    let row = |kind| rows.iter().find(|row| row["type"] == kind).unwrap();
    assert_eq!(row("pack")["path"]["text"], path.to_str().unwrap());
    assert!(row("packed")["saved"].as_u64().unwrap() > 1 << 20);
    assert_eq!(all(), before);
    assert!(!loose(&main) && loose(&clone));
    assert!(keep.with_extension("pack").exists() && keep.exists());
    let left = fs::read_dir(main.join(".git/objects")).unwrap();
    let left = left.map(|entry| entry.unwrap().file_name());
    assert_eq!(
        left.collect::<BTreeSet<_>>(),
        ["info", "pack"].map(Into::into).into()
    );
    git(&main, &["fsck", "--full", "--strict"]);
    // There is nothing to undo.
    assert!(!tmp.path().join(".buildshed").exists());
    let again = run_ok("clean", tmp.path(), &["--compress"]);
    assert!(again.ends_with("Nothing to clean.\n"), "{again}");
}

#[test]
fn repositories_in_use_or_kept_are_not_packed() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    repo(root);
    loosen(root);
    let offered = |age: &[&str]| {
        let flags = [age, &["--compress"]].concat();
        run_ok("scan", root, &flags).contains("PACK ")
    };
    assert!(offered(ANY_AGE) && !offered(DEFAULT_AGE));
    for marker in [".git/index.lock", ".git/gc.pid", ".buildshedkeep"] {
        fs::write(root.join(marker), "").unwrap();
        assert!(!offered(ANY_AGE), "{marker}");
        fs::remove_file(root.join(marker)).unwrap();
    }
    #[cfg(unix)]
    {
        let objects = root.join(".git/objects");
        fs::rename(&objects, root.join(".git/shared")).unwrap();
        std::os::unix::fs::symlink("shared", &objects).unwrap();
        assert!(!offered(ANY_AGE));
    }
}

#[test]
fn what_a_killed_git_left_goes_but_nothing_that_git_can_read() {
    let tmp = tempdir().unwrap();
    let main = tmp.path().join("main");
    repo(&main);
    let clone = tmp.path().join("clone");
    git(tmp.path(), &["clone", "-q", "--shared", "main", "clone"]);
    let objects = main.join(".git/objects");
    let name = git(&main, &["rev-parse", "HEAD"]);
    let old = SystemTime::now() - Duration::from_secs(48 * 60 * 60);
    let leftover = |path: &str| {
        write(&objects.join(path), vec![b'x'; 1 << 20]);
        set_modified(&objects.join(path), old);
    };
    let object = format!("{}/tmp_obj_aB3dE6", &name[..2]);
    let left = ["pack/tmp_pack_aB3dE6", "pack/tmp_idx_aB3dE6", &object];
    left.into_iter().for_each(leftover);
    // Of another Git that still writes, of a user, and of no known origin.
    write(&objects.join("pack/tmp_pack_active"), "PACK");
    let kept = ["pack/tmp_backup.tar", "pack/notes", "pack/saved_pack_a"];
    kept.into_iter().for_each(leftover);
    let before = [&main, &clone].map(|dir| state(dir));

    // Not from the repository that borrows its objects.
    assert!(!run_ok("scan", &clone, &["--compress"]).contains("PACK"));
    assert!(!run_ok("scan", &main, &[]).contains("PACK"));
    let preview = run_ok("scan", &main, &["--compress"]);
    let expected = "[0 loose objects, 3 temporary files of a killed Git]";
    assert!(preview.contains(expected), "{preview}");
    let report = run_ok("clean", &main, &["--compress"]);
    assert!(report.contains("3.0 MiB"), "{report}");
    assert!(left.iter().all(|path| !objects.join(path).exists()));
    assert!(kept.iter().all(|path| objects.join(path).exists()));
    assert!(objects.join("pack/tmp_pack_active").exists());
    assert_eq!([&main, &clone].map(|dir| state(dir)), before);
}

#[test]
fn packing_changes_no_other_repository() {
    let tmp = tempdir().unwrap();
    let (victim, root) = (tmp.path().join("victim"), tmp.path().join("victim/root"));
    repo(&victim);
    repo(&root);
    loosen(&victim);
    loosen(&root);
    let kept = || {
        let report = run_ok("clean", &root, &["--compress"]);
        assert!(!report.contains("PACK"), "{report}");
        assert!(loose(&victim));
        let packs = fs::read_dir(victim.join(".git/objects/pack")).unwrap();
        assert_eq!(packs.count(), 0);
    };
    git(&root, &["config", "core.worktree", "../.."]);
    kept();
    git(&root, &["config", "--unset", "core.worktree"]);
    #[cfg(unix)]
    {
        // The same object in both.
        let name = loosen(&root);
        let [objects, theirs] =
            [&root, &victim].map(|dir| dir.join(".git/objects").join(&name[..2]));
        fs::remove_dir_all(&objects).unwrap();
        std::os::unix::fs::symlink(&theirs, &objects).unwrap();
        kept();
        fs::remove_file(objects).unwrap();
    }
    // Git falls back to the directory itself if that looks like a repository.
    let head = root.join(".git/HEAD");
    fs::copy(&head, root.join("HEAD")).unwrap();
    fs::write(head, "").unwrap();
    fs::write(root.join("commondir"), "other").unwrap();
    git(&root, &["init", "--bare", "other"]);
    loosen(&root);
    kept();
}

#[test]
fn what_a_repository_says_cannot_control_the_terminal() {
    let tmp = tempdir().unwrap();
    let main = tmp.path().join("main");
    repo(&main);
    loosen(&main);
    // Git allows both in the name of a branch, and repeats them in its messages.
    let hostile = "x\u{9b}2J\u{202e}";
    linked(&main, &tmp.path().join("worktree"), hostile);
    git(&main, &["config", "pack.window", hostile]);
    let output = run("clean", tmp.path(), &["--compress"]);
    for text in [output.stdout, output.stderr] {
        let text = String::from_utf8(text).unwrap();
        assert!(text.contains(r"x\u{9b}2J\u{202e}"), "{text:?}");
        assert!(!text.contains(['\u{9b}', '\u{202e}']), "{text:?}");
    }
}

#[test]
fn a_damaged_repository_stays_and_runs_nothing_of_its_own() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    repo(root);
    let name = loosen(root);
    let object = |name: &str| root.join(".git/objects").join(&name[..2]).join(&name[2..]);
    // As in a partial clone, where Git fetches what it cannot read.
    partial_clone(root);
    let other = git(root, &["rev-parse", "HEAD:tracked"]);
    let intact = fs::read(object(&name)).unwrap();
    // Git reports neither before it packs them; only the first it cannot read.
    for damage in [Vec::new(), fs::read(object(other.trim())).unwrap()] {
        fs::remove_file(object(&name)).unwrap();
        fs::write(object(&name), &damage).unwrap();
        let output = buildshed("clean", root, &["--compress"]).output().unwrap();
        let warning = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success() && warning.contains("stays as it is: git "));
        assert!(!root.join("fetched").exists());
        assert_eq!(fs::read(object(&name)).unwrap(), damage);
        let packs = fs::read_dir(root.join(".git/objects/pack")).unwrap();
        let packs = packs.map(|entry| entry.unwrap().path());
        assert_eq!(packs.filter(|p| p.extension().is_some()).count(), 0);
    }
    fs::remove_file(object(&name)).unwrap();
    fs::write(object(&name), intact).unwrap();
    assert!(run_ok("clean", root, &["--compress"]).contains("PACKED "));
}
