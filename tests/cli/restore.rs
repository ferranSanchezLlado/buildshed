//! `restore`: unpacking what `clean` recorded, from a log that may lie.

use crate::common::{
    bin, cargo_project, clean, git, linked, node_output, ok, repo, run, run_ok, scan_json, write,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
};
use tempfile::tempdir;

const COMPRESS: &[&str] = &["--large=100KiB", "--compress"];

fn data() -> Vec<u8> {
    b"1,2,3\n".repeat(50_000)
}

fn log(root: &Path) -> PathBuf {
    root.join(".buildshed/log.jsonl")
}

fn restore(root: &Path) -> Output {
    bin().args(["restore", "--yes"]).arg(root).output().unwrap()
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

#[test]
fn restore_undoes_several_runs_in_a_moved_tree() {
    let tmp = tempdir().unwrap();
    let (old, root) = (tmp.path().join("old"), tmp.path().join("it's new"));
    for name in ["a.csv", "b/b.csv", "keep/c.csv"] {
        write(&old.join(name), data());
    }
    fs::write(old.join("keep/.buildshedkeep"), "").unwrap();
    cargo_project(&old.join("api"));
    cargo_project(&old.join("cli"));
    let answer = r#"{"outputs":{"1":{"stdout":"rustc 1.97.1 (a 2026-01-01)\nbinary: rustc"}}}"#;
    write(&old.join("api/target/.rustc_info.json"), answer);
    node_output(&old.join("web"), 100);
    cargo_project(&old.join("web/app"));
    write(&old.join("web/a.py"), "");
    write(&old.join("web/__pycache__/a.cpython-312.pyc"), "");
    let lib = old.join("lib");
    repo(&lib);
    write(&lib.join(".gitignore"), "target\n");
    write(&lib.join("Cargo.toml"), "");
    git(&lib, &["add", "."]);
    git(&lib, &["commit", "-m", "project"]);
    linked(&lib, &old.join("wt/topic"), "topic");
    cargo_project(&old.join("wt/topic"));
    git(&old.join("wt/topic"), &["checkout", "Cargo.toml"]);
    // The first run takes the output of the worktree, the second the worktree.
    clean(&old);
    assert!(old.join("wt/topic/tracked").exists() && !old.join("wt/topic/target").exists());
    run_ok("clean", &old, &[COMPRESS, &["--json"]].concat());
    assert!(!old.join("a.csv").exists() && old.join("keep/c.csv").exists());
    assert!(!old.join("wt/topic").exists());
    // Written the same way everywhere, to be restored on any system.
    let recorded = fs::read_to_string(log(&old)).unwrap();
    assert!(recorded.contains(r#""b/b.csv""#), "{recorded}");
    fs::rename(&old, &root).unwrap();
    cargo_project(&root.join("cli"));

    // Like `clean`, it previews and then needs an answer.
    let refused = bin().arg("restore").arg(&root).output().unwrap();
    assert!(!refused.status.success() && !root.join("a.csv").exists());
    assert!(text(&refused.stdout).starts_with("UNPACK    \"a.csv\"\n"));
    assert!(text(&refused.stderr).contains("rerun with --yes"));

    let report = ok(bin().args(["restore", "--yes"]).arg(&root));
    for name in ["a.csv", "b/b.csv"] {
        assert_eq!(fs::read(root.join(name)).unwrap(), data());
        assert!(!root.join(format!("{name}.zst")).exists());
    }
    let left = &report[report.find("WORKTREE").unwrap()..];
    let (command, rebuild) = left.split_once('\n').unwrap();
    let row = |project: &str, output, rest| {
        format!("REBUILD   {:?}  {rest}\n", Path::new(project).join(output))
    };
    let expected = [
        &row(
            "api",
            "target",
            r#""cargo build [--release]"  [last made with rustc 1.97.1]"#,
        ),
        &row("web", "node_modules", r#""npm ci""#),
        &row(
            &Path::new("web").join("app").to_string_lossy(),
            "target",
            r#""cargo build [--release]""#,
        ),
        "1 cache comes back when next used\n",
    ];
    assert_eq!(rebuild, expected.concat());
    // A second run finds nothing to unpack, so it needs no answer.
    assert_eq!(ok(bin().arg("restore").arg(&root)), left);

    #[cfg(unix)]
    {
        // Once the worktree is back, so is the output to rebuild inside it.
        let command = command.strip_prefix("WORKTREE  ").unwrap();
        ok(std::process::Command::new("sh").arg("-c").arg(command));
        assert!(root.join("wt/topic/tracked").exists());
        // Its commit is worth a line only once the branch has moved.
        let commit = git(&root.join("lib"), &["rev-parse", "topic"]);
        git(&root.join("lib"), &["worktree", "remove", "../wt/topic"]);
        git(&root.join("lib"), &["branch", "-D", "topic"]);
        let report = ok(bin().arg("restore").arg(&root));
        let line = format!("'topic'\n          the branch was at {commit}");
        assert!(report.contains(&line), "{report}");
        git(&root.join("lib"), &["branch", "topic", commit.trim()]);
        ok(std::process::Command::new("sh").arg("-c").arg(command));
        let report = ok(bin().arg("restore").arg(&root));
        assert!(!report.contains("WORKTREE"), "{report}");
        assert!(report.contains("\"wt/topic/target\""), "{report}");
    }
    #[cfg(not(unix))]
    assert!(command.starts_with("WORKTREE  git -C "));
}

#[test]
fn one_project_is_restored_from_the_log_above_it() {
    let tmp = tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (old, root) = (base.join("old"), base.join("new"));
    repo(&old.join("app"));
    write(&old.join("app/.gitignore"), "*.csv*\n");
    git(&old.join("app"), &["add", "."]);
    git(&old.join("app"), &["commit", "-m", "ignore"]);
    linked(&old.join("app"), &old.join("wt"), "topic");
    for name in ["app/a.csv", "app2/b.csv"] {
        write(&old.join(name), data());
    }
    cargo_project(&old.join("app2"));
    run_ok("clean", &old, COMPRESS);
    assert!(!old.join("wt").exists());
    fs::rename(&old, &root).unwrap();

    let (app, app2) = (root.join("app"), root.join("app2"));
    #[cfg(unix)]
    let app = {
        // The log above is that of the project, not that of a link to it.
        std::os::unix::fs::symlink(&app, base.join("link")).unwrap();
        base.join("link")
    };
    let output = restore(&app);
    let (stdout, stderr) = (text(&output.stdout), text(&output.stderr));
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.starts_with(&format!("Using the log in {root:?}")));
    let path = Path::new("app").join("a.csv");
    let unpacked = format!("UNPACK    {path:?}\nUNPACKED  {path:?}\n");
    // The worktree lay outside, but its repository did not.
    let rest = stdout.strip_prefix(&unpacked).expect(stdout);
    assert!(rest.starts_with("WORKTREE  git -C '") && rest.lines().count() == 1);
    assert_eq!(fs::read(root.join("app/a.csv")).unwrap(), data());
    assert!(app2.join("b.csv.zst").exists() && !app.join(".buildshed").exists());
    assert!(fs::read_to_string(log(&root)).unwrap().contains("restored"));

    let check = ok(bin().args(["restore", "--check"]).arg(&app2));
    assert!(check.contains("Checked 1 archive "), "{check}");
    let report = ok(bin().args(["restore", "--yes"]).arg(&app2));
    assert!(report.contains("UNPACKED") && report.contains("cargo build"));
    assert!(!report.contains("WORKTREE"), "{report}");
}

#[test]
fn restore_names_every_other_log_that_has_something_left() {
    let tmp = tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (root, app) = (base.join("old"), base.join("old/group/app"));
    write(&app.join("a.csv"), data());
    run_ok("clean", &app, COMPRESS);
    let refused = restore(&root);
    assert!(!refused.status.success());
    assert!(text(&refused.stderr).contains(&format!("one by one: [{app:?}]")));

    cargo_project(&app);
    write(&root.join("b.csv"), data());
    run_ok("clean", &root, COMPRESS);
    let report = |args: &[&str], dir: &Path| ok(bin().arg("restore").args(args).arg(dir));
    let other = |dir: &Path, why| {
        let dir = dir.to_str().unwrap().trim_start_matches(r"\\?\");
        format!("OTHER LOG buildshed restore '{dir}'  [{why}]\n")
    };
    let below = other(&app, "has its own log");
    assert!(report(&["--check"], &root).ends_with(&below));
    assert!(report(&["--yes"], &root).ends_with(&below));
    assert!(app.join("a.csv.zst").exists());
    let above = other(&root, "also covers this directory");
    let last = report(&["--yes"], &app);
    assert!(
        last.contains("UNPACKED") && last.ends_with(&above),
        "{last}"
    );
    cargo_project(&app);
    for dir in [&root, &app] {
        assert_eq!(report(&[], dir), "Nothing to restore.\n");
    }
    // In double quotes, a shell would run this name.
    let odd = root.join("$(x)\u{202e}");
    fs::rename(&app, &odd).unwrap();
    clean(&odd);
    let other = format!("OTHER LOG restore {odd:?} by hand  [has its own log]\n");
    assert_eq!(report(&[], &root), other);
}

#[test]
fn a_worktree_that_stayed_is_connected_again_after_a_move() {
    let tmp = tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (old, root) = (base.join("old"), base.join("it's new"));
    let repairs = |dir: &Path| {
        let report = ok(bin().args(["restore", "--yes"]).arg(dir));
        let rows = report.lines().filter_map(|l| l.strip_prefix("WORKTREE  "));
        rows.map(str::to_owned).collect::<Vec<_>>()
    };
    repo(&old.join("lib"));
    for (path, branch) in [("old/wt", "wt"), ("old/locked", "locked"), ("out", "out")] {
        linked(&old.join("lib"), &base.join(path), branch);
        write(&base.join(path).join("note"), "unsaved");
    }
    git(&old.join("lib"), &["worktree", "lock", "../locked"]);
    write(&old.join("a.csv"), data());
    run_ok("clean", &old, COMPRESS);
    assert_eq!(repairs(&old), [""; 0]);
    #[cfg(unix)]
    {
        // Repairing a copy would take the worktree outside from the original.
        let (copy, sh) = (base.join("copy"), std::process::Command::new);
        ok(sh("cp").arg("-R").arg(&old).arg(&copy));
        assert_eq!(repairs(&copy), [""; 0]);
        // Nor while only a part of the original is where it was.
        fs::rename(old.join("lib"), old.join("moved")).unwrap();
        assert_eq!(repairs(&copy), [""; 0]);
        fs::rename(old.join("moved"), old.join("lib")).unwrap();
        fs::rename(&old, &root).unwrap();
        // Nor while the repository also leads to what is not its own, logged or not.
        let foreign = root.join("lib/.git/worktrees/foreign");
        write(
            &foreign.join("gitdir"),
            root.join("lib/.git").to_str().unwrap(),
        );
        assert_eq!(repairs(&root), [""; 0]);
        fs::remove_dir_all(foreign).unwrap();
        for command in repairs(&root) {
            ok(sh("sh").arg("-c").arg(command));
        }
        for checkout in [root.join("wt"), root.join("locked"), base.join("out")] {
            assert_eq!(git(&checkout, &["status", "--porcelain"]), "?? note\n");
        }
        assert_eq!(repairs(&root), [""; 0]);
    }
    #[cfg(not(unix))]
    {
        fs::rename(&old, &root).unwrap();
        assert_eq!(repairs(&root).len(), 3);
    }
}

#[test]
fn a_record_lasts_until_a_restore_not_until_another_kind_of_change() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let (file, archive) = (root.join("target"), root.join("target.zst"));
    write(&file, data());
    run_ok("clean", root, COMPRESS);
    cargo_project(root);
    clean(root);
    assert!(archive.exists() && !file.exists());
    assert!(restore(root).status.success());
    assert_eq!(fs::read(&file).unwrap(), data());
    assert!(!archive.exists());
    // The user archives the file again, so this archive is not ours to remove.
    fs::write(&archive, zstd::encode_all(&data()[..], 1).unwrap()).unwrap();
    fs::remove_file(&file).unwrap();
    assert!(!text(&restore(root).stdout).contains("UNPACK"));
    assert!(archive.exists() && !file.exists());
}

#[test]
fn a_lost_or_damaged_archive_is_noticed_and_a_check_changes_nothing() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let check = || {
        let mut command = bin();
        command.args(["restore", "--check"]).arg(root);
        command.output().unwrap()
    };
    let names = [
        "back", "cut", "deleted", "good", "lost", "other", "taken", "unpacked",
    ];
    for name in names {
        write(&root.join(name), data());
    }
    run_ok("clean", root, COMPRESS);
    assert_eq!(text(&check().stdout).matches("OK ").count(), names.len());
    assert!(check().status.success());

    let archive = |name: &str| root.join(format!("{name}.zst"));
    let whole = fs::read(archive("cut")).unwrap();
    for name in ["back", "cut"] {
        fs::write(archive(name), &whole[..whole.len() - 1]).unwrap();
    }
    write(&root.join("back"), data());
    fs::write(archive("other"), zstd::encode_all(&b"x"[..], 1).unwrap()).unwrap();
    fs::remove_file(archive("lost")).unwrap();
    // Neither directory is the file.
    for name in ["lost", "taken"] {
        fs::create_dir(root.join(name)).unwrap();
    }
    fs::rename(archive("unpacked"), root.join("elsewhere")).unwrap();
    write(&root.join("unpacked"), data());
    // Only planned, as after an interrupted run, and deleted since.
    let planned = r#"{"type":"compressed","path":{"text":"deleted"}}"#;
    let listed = r#"{"type":"deleted","path":{"text":".venv"},"hint":"x","saved":"1-venv.txt"}"#;
    let recorded = fs::read_to_string(log(root)).unwrap() + planned + "\n" + listed;
    fs::write(log(root), &recorded).unwrap();
    fs::remove_file(archive("deleted")).unwrap();

    let output = check();
    assert!(!output.status.success());
    let expected = "DAMAGED   \"back\"\nDAMAGED   \"cut\"\nOK        \"good\"\n\
        DAMAGED   \"other\"\nOK        \"taken\"\nMISSING   \"lost\"\nBLOCKED   \"taken\"\n";
    let list = format!(
        "MISSING   {:?}\n",
        Path::new(".buildshed/saved/1-venv.txt")
            .iter()
            .collect::<PathBuf>()
    );
    assert_eq!(text(&output.stdout), expected.to_owned() + &list);
    assert!(!text(&output.stderr).contains("the log is damaged"));
    fs::write(log(root), recorded.clone() + "\n{\"type\":\"arch").unwrap();
    assert!(text(&check().stderr).contains("the log is damaged: 1 line cannot be read"));
    fs::write(log(root), &recorded).unwrap();
    assert_eq!(fs::read_to_string(log(root)).unwrap(), recorded);
    assert!(archive("good").exists() && !root.join("good").exists());

    let output = restore(root);
    assert!(!output.status.success());
    assert!(text(&output.stdout).contains("MISSING   \"lost\"\n"));
    assert!(text(&output.stdout).contains(&list));
    assert!(text(&output.stderr).contains("\"lost\": neither the file nor its archive"));
    assert_eq!(fs::read(root.join("good")).unwrap(), data());
    // One of another size is not the archive of this file.
    assert!(archive("other").exists() && !root.join("other").exists());
    assert!(archive("taken").exists() && root.join("taken").is_dir());
}

#[test]
fn a_file_stays_unless_its_archive_is_recorded() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    write(&root.join("a.csv"), data());
    fs::create_dir(root.join(".buildshed")).unwrap();
    // Room for the plan, but not for what became of it.
    let full = fs::File::create(log(root)).unwrap();
    full.set_len((64 << 20) - 60).unwrap();
    drop(full);
    let output = run("clean", root, COMPRESS);
    let stderr = text(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("the log is full"), "{stderr}");
    assert!(!stderr.contains("nothing changed"), "{stderr}");
    assert_eq!(fs::read(root.join("a.csv")).unwrap(), data());
}

#[cfg(unix)]
#[test]
fn an_archive_replaced_while_it_is_unpacked_stays() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("root");
    let (archive, newer) = (root.join("a.zst"), tmp.path().join("newer"));
    write(
        &archive,
        zstd::encode_all(&vec![0; 64 << 20][..], 1).unwrap(),
    );
    write(&newer, "newer");
    write(&log(&root), r#"{"type":"compressed","path":{"text":"a"}}"#);
    let mut command = bin();
    let mut child = command
        .args(["restore", "--yes"])
        .arg(&root)
        .spawn()
        .unwrap();
    // Its temporary file shows that it has opened the archive.
    let unpacking = || {
        let mut entries = fs::read_dir(&root).unwrap();
        entries.any(|entry| {
            entry
                .unwrap()
                .file_name()
                .as_encoded_bytes()
                .starts_with(b".buildshed-")
        })
    };
    while !unpacking() && child.try_wait().unwrap().is_none() {}
    fs::rename(&newer, &archive).unwrap();
    child.wait().unwrap();
    assert_eq!(fs::read(&archive).unwrap(), b"newer");
    assert_eq!(fs::metadata(root.join("a")).unwrap().len(), 64 << 20);
}

#[cfg(unix)]
#[test]
fn an_archive_stays_on_record_until_its_file_is_durable() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempdir().unwrap();
    let (root, dir) = (tmp.path(), tmp.path().join("dir"));
    write(&dir.join("a.csv"), data());
    run_ok("clean", root, COMPRESS);
    // A directory that cannot be opened cannot be synced.
    let mode = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o300);
    let readable = fs::read_dir(&dir).is_ok();
    let output = restore(root);
    mode(0o700);
    if readable {
        return; // The tests run as root.
    }
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("its archive stays"));
    assert!(!fs::read_to_string(log(root)).unwrap().contains("restored"));
    // As after a crash that lost the name.
    fs::remove_file(dir.join("a.csv")).unwrap();
    assert!(restore(root).status.success());
    assert_eq!(fs::read(dir.join("a.csv")).unwrap(), data());
}

#[cfg(unix)]
#[test]
fn an_archive_that_is_more_than_its_contents_stays() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    write(&root.join("a.csv"), data());
    run_ok("clean", root, COMPRESS);
    let archive = root.join("a.csv.zst");
    fs::hard_link(&archive, root.join("backup")).unwrap();
    let output = restore(root);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("its archive stays"));
    assert!(archive.exists() && fs::read(root.join("a.csv")).unwrap() == data());
}

#[cfg(unix)]
#[test]
fn a_path_that_cannot_be_checked_is_an_error_but_does_not_stop_the_rest() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    write(
        &root.join("good.zst"),
        zstd::encode_all(&b"data"[..], 1).unwrap(),
    );
    let long = "x".repeat(300);
    // Nothing lies beneath a file, so the second path is only absent.
    let lines = [&long, "good.zst/x", "good"]
        .map(|name| format!(r#"{{"type":"compressed","path":{{"text":"{name}"}}}}"#));
    write(&log(root), lines.join("\n"));
    let output = restore(root);
    assert!(!output.status.success() && root.join("good").exists());
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with(&format!("error: cannot check {long:?}: ")),
        "{stderr}"
    );
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
}

#[test]
fn a_hostile_or_damaged_log_cannot_reach_outside_or_stop_the_rest() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("root");
    let packed = zstd::encode_all(&b"data"[..], 1).unwrap();
    for name in ["outside.zst", "real/linked.zst", "root/good.zst"] {
        write(&tmp.path().join(name), &packed);
    }
    write(&root.join("bad.zst"), "not zstd");
    write(&root.join("empty.zst"), "");
    write(&root.join("cut.zst"), &packed[..packed.len() - 1]);
    write(&root.join("both.zst"), &packed);
    write(&root.join("both"), "newer");
    #[cfg(unix)]
    std::os::unix::fs::symlink(tmp.path().join("real"), root.join("link")).unwrap();
    let absolute = serde_json::to_string(&tmp.path().join("outside")).unwrap();
    let mut lines = vec![
        r#"{"type":"compressed","path":{"text":"../outside"}}"#.to_owned(),
        format!(r#"{{"type":"compressed","path":{{"text":{absolute}}}}}"#),
        r#"{"type":"deleted","path":{"text":"a/../../x"},"hint":"x"}"#.to_owned(),
        r#"{"type":"worktree","path":{"text":"w"},"owner":{"text":".."},"branch":"b","head":""}"#
            .to_owned(),
        r#"{"type":"worktree","path":{"text":"w\u202e"},"owner":{"text":""},"branch":"b"}"#
            .to_owned(),
        r#"{"type":"future","path":{"text":"good"}}"#.to_owned(),
        r#"{"type":"compr"#.to_owned(),
        "\u{0}\u{1b}[2J".to_owned(),
    ];
    for name in ["bad", "both", "cut", "empty", "gone", "good", "link/linked"] {
        lines.push(format!(
            r#"{{"type":"compressed","path":{{"text":"{name}"}}}}"#
        ));
    }
    let odd = r#""made_with":"Python 3;id","saved":"../../outside.zst""#;
    lines.push(format!(
        r#"{{"type":"deleted","path":{{"text":"t"}},"hint":"\u001b[2J\nmake",{odd}}}"#
    ));
    write(&log(&root), lines.join("\n"));

    let output = restore(&root);
    let (stdout, stderr) = (text(&output.stdout), text(&output.stderr));
    assert!(!output.status.success());
    assert!(stderr.contains("ignored 7 invalid lines"), "{stderr}");
    assert!(stdout.contains("UNPACKED  \"good\"\n"), "{stdout}");
    assert!(
        stdout.contains("KEPT      \"both\" and its archive"),
        "{stdout}"
    );
    let by_hand = r#"w\u{202e}" by hand, from branch "b" of "#;
    assert!(stdout.contains(by_hand), "{stdout}");
    assert!(stdout.ends_with("REBUILD   \"t\"  \"\\u{1b}[2J\\nmake\"\n"));
    assert_eq!(fs::read(root.join("good")).unwrap(), b"data");
    assert_eq!(fs::read(root.join("both")).unwrap(), b"newer");
    for kept in ["bad.zst", "cut.zst", "empty.zst", "both.zst"] {
        assert!(root.join(kept).exists(), "{kept}");
    }
    for absent in [
        "outside",
        "real/linked",
        "root/bad",
        "root/cut",
        "root/empty",
    ] {
        assert!(!tmp.path().join(absent).exists(), "{absent}");
    }
}

#[test]
fn an_unusable_log_stops_clean_before_any_change() {
    let tmp = tempdir().unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let blocks: &[fn(&Path, &Path)] = &[
        |root, _| fs::write(root.join(".buildshed"), "").unwrap(),
        |root, _| fs::create_dir_all(log(root)).unwrap(),
        #[cfg(unix)]
        |root, outside| std::os::unix::fs::symlink(outside, root.join(".buildshed")).unwrap(),
        #[cfg(unix)]
        |root, outside| {
            fs::create_dir(root.join(".buildshed")).unwrap();
            std::os::unix::fs::symlink(outside.join("log"), log(root)).unwrap();
        },
    ];
    for (i, block) in blocks.iter().enumerate() {
        let root = tmp.path().join(i.to_string());
        cargo_project(&root);
        block(&root, &outside);
        let output = run("clean", &root, &[]);
        assert!(!output.status.success(), "{i}");
        assert!(text(&output.stderr).contains("nothing changed: cannot record"));
        assert!(root.join("target/release/app").exists(), "{i}");
        assert!(!restore(&root).status.success(), "{i}");
    }
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    #[cfg(unix)]
    {
        let root = tmp.path().join("hard-link");
        cargo_project(&root);
        fs::create_dir(root.join(".buildshed")).unwrap();
        fs::hard_link(root.join("Cargo.toml"), log(&root)).unwrap();
        assert!(!run("clean", &root, &[]).status.success());
        assert!(root.join("target/release/app").exists());
    }
    // Without a change there is nothing to record.
    run_ok("clean", &outside, &["--json"]);
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn the_log_is_invisible_to_git_and_to_later_scans() {
    let tmp = tempdir().unwrap();
    let owner = tmp.path().join("owner");
    let checkout = tmp.path().join("checkout");
    repo(&owner);
    fs::write(owner.join(".gitignore"), "target\n").unwrap();
    cargo_project(&owner);
    git(&owner, &["add", "."]);
    git(&owner, &["commit", "-m", "project"]);
    linked(&owner, &checkout, "topic");
    // Only the output: rewriting a tracked file makes it dirty where Git converts line ends.
    write(&checkout.join("target/.rustc_info.json"), "{}");

    // Scanned directly, the checkout holds its own log, yet it still counts as clean.
    for root in [&checkout, &owner] {
        clean(root);
        assert!(log(root).exists());
        assert!(!root.join("target").exists());
        assert_eq!(git(&owner, &["status", "--porcelain"]), "");
    }
    assert!(!checkout.exists());
    let report = ok(bin().arg("restore").arg(&owner));
    assert!(report.contains(" 'topic'\n"), "{report}");
    let rows = scan_json(&owner, &["--large=0", "--compress"]);
    assert!(!format!("{rows:?}").contains(".buildshed"), "{rows:?}");
    // Nor does the log of the owner keep its worktrees.
    linked(&owner, &checkout, "later");
    clean(&owner);
    assert!(!checkout.exists());
}
