//! Age-gated removal of stale linked Git worktrees, against real registrations.

use crate::common::{
    ANY_AGE, DEFAULT_AGE, buildshed, git, jsonl, linked, ok, repo, run_ok, scan_json, write,
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

/// Runs a successful `buildshed <action> <root> <flags...>` from `cwd`.
fn run_in(cwd: &Path, action: &str, root: &Path, flags: &[&str]) -> String {
    ok(buildshed(action, root, flags).current_dir(cwd))
}

fn age_tree(owner: &Path, checkout: &Path, branch: &str) {
    // Test-only aging of the linked tree and its per-worktree metadata.
    let gitdir = git(checkout, &["rev-parse", "--absolute-git-dir"]);
    let gitdir = Path::new(gitdir.trim());
    for path in [
        checkout.to_owned(),
        checkout.join("tracked"),
        checkout.join(".git"),
        gitdir.to_owned(),
        gitdir.join("index"),
        gitdir.join("HEAD"),
        gitdir.join("logs/HEAD"),
        owner.join(".git/logs/refs/heads").join(branch),
        owner.join(".git/refs/heads").join(branch),
    ] {
        if path.exists() {
            let mut options = fs::File::options();
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.access_mode(0x100).custom_flags(0x02000000);
            }
            #[cfg(not(windows))]
            options.read(true);
            let file = options.open(path).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(946684800))
                .unwrap();
        }
    }
}

#[test]
fn default_cutoff_keeps_recent_checkout_and_clean_keeps_branch() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main checkout");
    let checkout = root.join("linked checkout with spaces");
    repo(&main);
    linked(&main, &checkout, "keep-branch");

    let report = run_ok("scan", &root, ANY_AGE);
    assert!(report.contains("WORKTREE"), "{report}");
    assert!(checkout.join(".git").exists());

    let report = run_ok("clean", &root, &["--verbose", "--older-than=7d"]);
    let row =
        r#"PROTECTED           -  "linked checkout with spaces"  [modified within --older-than]"#;
    assert!(checkout.exists() && report.contains(row), "{report}");

    run_ok("clean", &root, ANY_AGE);
    assert!(!checkout.exists());
    assert!(git(&main, &["branch", "--list", "keep-branch"]).contains("keep-branch"));
    assert!(!git(&main, &["worktree", "list", "--porcelain"]).contains(checkout.to_str().unwrap()));
    let recreated = root.join("recreated checkout");
    git(
        &main,
        &[
            "worktree",
            "add",
            recreated.to_str().unwrap(),
            "keep-branch",
        ],
    );
    assert_eq!(
        fs::read_to_string(recreated.join("tracked")).unwrap(),
        "base"
    );
    assert!(main.join("tracked").exists());
    run_ok("clean", &root, ANY_AGE);
}

#[test]
fn removes_external_checkout_but_keeps_locked_detached_and_main() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main checkout");
    let outside = temp.path().join("outside");
    repo(&main);
    let detached = root.join("detached");
    linked(&main, &detached, "detached-temp");
    git(&detached, &["checkout", "--detach"]);
    let locked = root.join("locked");
    linked(&main, &locked, "locked-temp");
    git(&main, &["worktree", "lock", locked.to_str().unwrap()]);
    linked(&main, &outside, "outside-temp");

    run_ok("clean", &root, ANY_AGE);
    assert!(detached.exists());
    assert!(locked.exists());
    assert!(!outside.exists());
    assert!(main.exists());
    run_ok("clean", &main, ANY_AGE);
    assert!(main.exists());
}

#[test]
fn main_checkout_outside_root_does_not_make_root_eligible() {
    let temp = tempdir().unwrap();
    let main = temp.path().join("main");
    let root = temp.path().join("archive");
    repo(&main);
    fs::create_dir(&root).unwrap();
    let checkout = root.join("linked checkout");
    linked(&main, &checkout, "inside-root");
    run_ok("clean", &root, ANY_AGE);
    assert!(checkout.join("tracked").exists());
    assert!(main.exists());
}

#[test]
fn default_scan_then_clean_linked_trees_from_a_nested_project() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("workspace");
    let owner = root.join("projects/app");
    let inside = root.join("inside-worktree");
    let external = temp.path().join("external-worktree");
    repo(&owner);
    linked(&owner, &external, "topic");
    linked(&owner, &inside, "other-topic");
    age_tree(&owner, &external, "topic");
    age_tree(&owner, &inside, "other-topic");
    let output = run_in(&owner, "scan", &root, DEFAULT_AGE);
    let worktrees: Vec<_> = output
        .lines()
        .filter(|line| line.starts_with("WORKTREE"))
        .collect();
    assert_eq!(worktrees.len(), 2, "{output}");
    assert!(
        worktrees
            .iter()
            .any(|line| line.contains("\"inside-worktree\"")),
        "{output}"
    );
    let external_canonical = external.canonicalize().unwrap();
    assert!(
        worktrees
            .iter()
            .any(|line| line.contains(&format!("{external_canonical:?}"))),
        "{output}"
    );
    assert!(
        output.contains("2 candidates") && inside.exists() && external.exists(),
        "{output}"
    );
    let rows = jsonl(&run_in(
        &owner,
        "scan",
        &root,
        &["--json", "--older-than=7d"],
    ));
    assert!(rows.iter().any(|row| row["type"] == "worktree"
        && row["branch"] == "topic"
        && row["path"]["text"] == external_canonical.to_str().unwrap()));
    assert!(rows.iter().any(|row| row["v"] == 1
        && row["type"] == "worktree"
        && row["branch"] == "other-topic"
        && row["path"]["text"] == "inside-worktree"
        && row["bytes"].is_number()));
    assert_eq!(rows.last().unwrap()["candidates"], 2);
    let output = run_in(&owner, "clean", &root, DEFAULT_AGE);
    assert!(output.contains("Deleted 2 outputs"), "{output}");
    assert!(!external.exists() && !inside.exists());
    git(&owner, &["show-ref", "--verify", "refs/heads/topic"]);
}

#[test]
fn unsaved_work_locks_markers_nested_repos_and_the_current_checkout_are_protected() {
    let temp = tempdir().unwrap();
    let owner = temp.path().join("project");
    repo(&owner);
    git(&owner, &["config", "core.excludesfile", ""]);
    fs::write(owner.join(".git/info/exclude"), "ignored-file\n").unwrap();
    let path = |name: &str| temp.path().join(name);
    let protected = [
        "current",
        "dirty",
        "staged",
        "untracked",
        "ignored",
        "intent-to-add",
        "locked",
        "marker",
        "nested-repo",
    ];
    for name in protected.iter().chain(&["stale"]) {
        linked(&owner, &path(name), name);
    }
    fs::write(path("dirty").join("tracked"), "dirty").unwrap();
    fs::write(path("staged").join("tracked"), "staged").unwrap();
    git(&path("staged"), &["add", "tracked"]);
    fs::write(path("untracked").join("new-file"), "keep").unwrap();
    fs::write(path("ignored").join("ignored-file"), "keep").unwrap();
    fs::write(path("intent-to-add").join("new-file"), "keep").unwrap();
    git(
        &path("intent-to-add"),
        &["add", "--intent-to-add", "new-file"],
    );
    git(
        &owner,
        &["worktree", "lock", path("locked").to_str().unwrap()],
    );
    write(&path("marker").join("config/.buildshedkeep"), "");
    git(&path("marker"), &["add", "config/.buildshedkeep"]);
    git(&path("marker"), &["commit", "-m", "keep this checkout"]);
    fs::create_dir(path("nested-repo").join("vendor")).unwrap();
    git(&path("nested-repo"), &["init", "vendor"]);

    let mut flags = vec!["--verbose"];
    flags.extend(ANY_AGE);
    let output = run_in(&path("current"), "clean", &owner, &flags);
    let expected = format!(
        "{:?}  [keep marker]",
        path("marker").canonicalize().unwrap()
    );
    assert!(
        output
            .lines()
            .any(|line| line.starts_with("PROTECTED") && line.ends_with(&expected)),
        "{output}"
    );
    for name in protected {
        assert!(path(name).exists(), "removed {name}\n{output}");
    }
    assert!(!path("stale").exists(), "{output}");
}

/// A Cargo output whose empty manifest matches the one committed by the owner.
fn target(project: &Path) {
    write(&project.join("Cargo.toml"), "");
    write(&project.join("target/.rustc_info.json"), "{}");
}

#[test]
fn malformed_repositories_block_descendant_cleanup_but_retained_worktrees_do_not() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("workspace");
    let owner = root.join("z-owner");
    let linked_path = root.join("a-linked");
    let broken = root.join("broken");
    let corrupt_index = root.join("corrupt-index");
    let healthy = root.join("healthy");
    repo(&owner);
    fs::write(owner.join(".git/info/exclude"), "target/\n").unwrap();
    fs::write(owner.join("Cargo.toml"), "").unwrap();
    git(&owner, &["add", "Cargo.toml"]);
    git(&owner, &["commit", "-qm", "add manifest"]);
    linked(&owner, &linked_path, "topic");
    target(&linked_path);
    target(&broken);
    fs::create_dir(broken.join(".git")).unwrap();
    repo(&corrupt_index);
    target(&corrupt_index);
    fs::write(corrupt_index.join(".git/index"), "corrupt index").unwrap();
    target(&healthy);
    age_tree(&owner, &linked_path, "topic");
    let output = run_in(temp.path(), "clean", &root, ANY_AGE);
    // The worktree is dirty, but its owner is in scope.
    assert!(!linked_path.join("target").exists(), "{output}");
    assert!(linked_path.join("tracked").exists());
    assert!(broken.join("target").exists());
    assert!(corrupt_index.join("target").exists());
    assert!(!healthy.join("target").exists(), "{output}");
    // Explicitly targeting a verified linked project permits its ordinary cleanup.
    target(&linked_path);
    let output = run_in(temp.path(), "clean", &linked_path, ANY_AGE);
    assert!(!linked_path.join("target").exists(), "{output}");
}

#[test]
fn linked_root_scan_leaves_itself_and_sibling_worktrees_outside_it() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("workspace");
    let owner = temp.path().join("owner");
    let requested = root.join("linked-project");
    let sibling = temp.path().join("external-sibling");
    let unrelated = temp.path().join("unrelated");
    let unrelated_sibling = temp.path().join("unrelated-sibling");
    repo(&owner);
    linked(&owner, &requested, "current");
    linked(&owner, &sibling, "topic");
    repo(&unrelated);
    linked(&unrelated, &unrelated_sibling, "topic");
    age_tree(&owner, &requested, "current");
    age_tree(&owner, &sibling, "topic");
    age_tree(&unrelated, &unrelated_sibling, "topic");
    let output = run_in(temp.path(), "clean", &root, DEFAULT_AGE);
    assert!(sibling.exists(), "{output}");

    // A copied pointer to a known worktree does not establish ownership.
    let fake = root.join("fake");
    fs::create_dir(&fake).unwrap();
    fs::copy(requested.join(".git"), fake.join(".git")).unwrap();
    let output = run_in(temp.path(), "clean", &fake, DEFAULT_AGE);
    assert!(sibling.exists(), "{output}");

    // Only a scan root containing the owner may offer its outside worktrees.
    let output = run_in(&requested, "clean", &requested, DEFAULT_AGE);
    assert!(!output.contains("WORKTREE"), "{output}");
    assert!(sibling.exists(), "{output}");
    assert!(requested.join("tracked").exists());
    assert!(unrelated_sibling.exists() && owner.exists());

    let output = run_in(temp.path(), "clean", &owner, DEFAULT_AGE);
    assert!(!sibling.exists() && !requested.exists(), "{output}");
}

#[test]
fn submodule_root_cleans_its_own_outputs_but_not_the_superproject() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("library");
    let superproject = temp.path().join("superproject");
    for project in [&library, &superproject] {
        repo(project);
        write(&project.join(".gitignore"), "target/\n");
        target(project);
        git(project, &["add", ".gitignore", "Cargo.toml"]);
        git(project, &["commit", "-qm", "cargo"]);
    }
    fs::remove_dir_all(library.join("target")).unwrap();
    git(
        &superproject,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            library.to_str().unwrap(),
            "sub",
        ],
    );
    let submodule = superproject.join("sub");
    assert!(submodule.join(".git").is_file());
    target(&submodule);

    let rows = scan_json(&submodule, ANY_AGE);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0]["path"]["text"], "target");

    // Scanning the superproject does not enter the submodule.
    let output = run_in(temp.path(), "scan", &superproject, ANY_AGE);
    assert!(!output.contains("sub/target"), "{output}");

    let output = run_in(temp.path(), "clean", &submodule, ANY_AGE);
    assert!(!submodule.join("target").exists(), "{output}");
    assert!(submodule.join("Cargo.toml").exists());
    assert!(superproject.join("target").exists(), "{output}");
}

#[test]
fn protected_projects_do_not_extend_discovery_beyond_the_scan_root() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("workspace");
    let owner = root.join("kept/project");
    let checkout = temp.path().join("outside");
    repo(&owner);
    linked(&owner, &checkout, "topic");
    age_tree(&owner, &checkout, "topic");
    fs::write(root.join("kept/.buildshedkeep"), "").unwrap();
    let output = run_in(temp.path(), "clean", &root, DEFAULT_AGE);
    assert!(checkout.exists(), "{output}");
    assert!(!output.contains("WORKTREE"), "{output}");
}

#[test]
fn explicitly_selected_external_worktree_is_removed_without_deleting_branch() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main");
    let outside = temp.path().join("outside");
    repo(&main);
    linked(&main, &outside, "external-topic");

    let reported = outside.canonicalize().unwrap();
    let rows = scan_json(&main, &[]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["type"], "worktree");
    assert_eq!(rows[0]["path"]["text"].as_str(), reported.to_str());
    assert_eq!(rows[0]["bytes"], rows[1]["bytes"]);
    assert!(outside.exists());

    run_ok("clean", &main, &["--candidate", reported.to_str().unwrap()]);
    assert!(!outside.exists());
    assert!(git(&main, &["branch", "--list", "external-topic"]).contains("external-topic"));
}

#[test]
fn a_file_of_the_users_in_the_worktree_metadata_keeps_the_checkout() {
    let temp = tempdir().unwrap();
    let owner = temp.path().join("main");
    let checkout = temp.path().join("topic");
    repo(&owner);
    linked(&owner, &checkout, "topic");
    let own = owner.join(".git/worktrees/topic/investigation.patch");
    fs::write(&own, "").unwrap();
    run_ok("clean", temp.path(), ANY_AGE);
    assert!(own.exists() && checkout.exists());
    fs::remove_file(&own).unwrap();
    run_ok("clean", temp.path(), ANY_AGE);
    assert!(!checkout.exists());
}

#[test]
fn a_recently_written_file_deep_in_the_checkout_keeps_it() {
    let temp = tempdir().unwrap();
    let owner = temp.path().join("main");
    let checkout = temp.path().join("topic");
    repo(&owner);
    linked(&owner, &checkout, "topic");
    age_tree(&owner, &checkout, "topic");
    // The same content again: clean for Git, but in use.
    fs::write(checkout.join("tracked"), "base").unwrap();
    run_ok("clean", temp.path(), DEFAULT_AGE);
    assert!(checkout.exists());
    age_tree(&owner, &checkout, "topic");
    run_ok("clean", temp.path(), DEFAULT_AGE);
    assert!(!checkout.exists());
}

/// A repository `workspace/owner` that ignores `target/` and tracks `Cargo.toml`.
fn cargo_owner(workspace: &Path) -> PathBuf {
    let owner = workspace.join("owner");
    repo(&owner);
    write(&owner.join(".gitignore"), "target/\n");
    write(&owner.join("Cargo.toml"), "");
    git(&owner, &["add", "."]);
    git(&owner, &["commit", "-qm", "cargo"]);
    owner
}

#[test]
fn outputs_of_registered_worktrees_are_offered_by_their_own_rules() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("workspace");
    let owner = cargo_owner(&root);
    let path = |name: &str| root.join(name);
    for name in [
        "a-dirty",
        "b-stale",
        "c-locked",
        "d-tracked",
        "e-visible",
        "f-kept",
        "moved",
    ] {
        linked(&owner, &path(name), name);
        if name != "b-stale" {
            target(&path(name));
        }
    }
    // Inside the owner and another worktree, as tools that create them do.
    let nested = path("a-dirty").join(".worktrees/nested");
    linked(&owner, &nested, "nested");
    git(&nested, &["checkout", "-q", "--detach"]);
    target(&nested);
    let external = temp.path().join("external");
    linked(&owner, &external, "external");
    target(&external);

    write(&path("a-dirty").join("tracked"), "unsaved");
    git(
        &owner,
        &["worktree", "lock", path("c-locked").to_str().unwrap()],
    );
    // Only this worktree's index tracks a file in the output.
    git(
        &path("d-tracked"),
        &["add", "-f", "target/.rustc_info.json"],
    );
    // Only this worktree's rules no longer ignore it.
    write(&path("e-visible").join(".gitignore"), "");
    write(&path("f-kept").join(".buildshedkeep"), "");
    // Git still lists the old path of a worktree moved by hand.
    fs::rename(path("moved"), path("g-moved")).unwrap();
    // A copied pointer is not a registration.
    target(&path("h-copied"));
    fs::copy(path("a-dirty").join(".git"), path("h-copied/.git")).unwrap();

    let rows = scan_json(&root, ANY_AGE);
    let found: Vec<_> = rows[..rows.len() - 1]
        .iter()
        .map(|row| {
            let kind = row["reason"].as_str().or(row["type"].as_str()).unwrap();
            let path = Path::new(row["path"]["text"].as_str().unwrap()).to_owned();
            (path, kind)
        })
        .collect();
    let dirty = Path::new("a-dirty");
    let expected = [
        // Worktrees reported as a whole come first, then paths in walking order.
        (external.canonicalize().unwrap(), "changed_worktree"),
        (dirty.to_owned(), "changed_worktree"),
        (dirty.join(".worktrees/nested"), "locked_or_detached"),
        (Path::new("c-locked").to_owned(), "locked_or_detached"),
        (Path::new("d-tracked").to_owned(), "changed_worktree"),
        (Path::new("e-visible").to_owned(), "changed_worktree"),
        (Path::new("f-kept").to_owned(), "keep_marker"),
        (Path::new("d-tracked").join("target"), "tracked_files"),
        (Path::new("e-visible").join("target"), "not_ignored"),
        (Path::new("g-moved").to_owned(), "separate_checkout"),
        (Path::new("h-copied").to_owned(), "separate_checkout"),
        // Sized rows follow, largest first. The stale worktree is offered whole.
        (Path::new("b-stale").to_owned(), "worktree"),
        (dirty.join(".worktrees/nested/target"), "candidate"),
        (dirty.join("target"), "candidate"),
    ];
    assert_eq!(found, expected);
    assert_eq!(rows, scan_json(&root, ANY_AGE));

    run_ok("clean", &root, ANY_AGE);
    assert!(!path("a-dirty").join("target").exists() && !nested.join("target").exists());
    assert_eq!(
        fs::read_to_string(path("a-dirty").join("tracked")).unwrap(),
        "unsaved"
    );
    assert!(!path("b-stale").exists());
    for name in [
        "c-locked",
        "d-tracked",
        "e-visible",
        "f-kept",
        "g-moved",
        "h-copied",
    ] {
        assert!(path(name).join("target").exists(), "{name}");
    }
    assert!(external.join("target").exists());
}

#[test]
fn outputs_of_a_worktree_need_its_owner_in_scope() {
    let temp = tempdir().unwrap();
    let owner = cargo_owner(temp.path());
    let root = temp.path().join("elsewhere");
    let checkout = root.join("topic");
    linked(&owner, &checkout, "topic");
    target(&checkout);
    let kept = |root: &Path| {
        run_ok("clean", root, ANY_AGE);
        assert!(checkout.join("target").exists());
    };
    kept(&root);
    write(&owner.join(".buildshedkeep"), "");
    kept(temp.path());
    fs::remove_file(owner.join(".buildshedkeep")).unwrap();
    // `--only` leaves out the worktree itself, not its outputs.
    let rows = scan_json(temp.path(), &["--older-than=0", "--only=cargo"]);
    assert_eq!(rows.len(), 2, "{rows:?}");
    // Its large files are compressed like those of any project.
    write(&checkout.join("target.log"), "line\n".repeat(4096));
    write(&checkout.join(".gitignore"), "target/\n*.log*\n");
    let flags = ["--older-than=0", "--large=16KiB", "--compress"];
    run_ok("clean", temp.path(), &flags);
    assert!(!checkout.join("target").exists());
    assert!(!checkout.join("target.log").exists());
    assert!(checkout.join("target.log.zst").exists());
}

#[test]
fn a_reftable_repository_does_not_stop_the_scan() {
    let temp = tempdir().unwrap();
    let owner = temp.path().join("main");
    let mut init = std::process::Command::new("git");
    let init = init.args(["init", "--ref-format=reftable"]).arg(&owner);
    if !init.output().unwrap().status.success() {
        return; // Git before 2.45
    }
    git(&owner, &["config", "user.email", "test@example.com"]);
    git(&owner, &["config", "user.name", "Test"]);
    git(&owner, &["commit", "--allow-empty", "-m", "initial"]);
    linked(&owner, &temp.path().join("topic"), "topic");
    target(&temp.path().join("other"));
    run_ok("clean", temp.path(), ANY_AGE);
    assert!(!temp.path().join("other/target").exists());
}

#[test]
fn only_commits_that_nothing_else_names_keep_a_worktree() {
    let temp = tempdir().unwrap();
    let owner = temp.path().join("main");
    repo(&owner);
    let path = |name: &str| temp.path().join(name);
    let commit = |dir: &Path, message: &str| {
        git(dir, &["commit", "-q", "--allow-empty", "-m", message]);
        git(dir, &["rev-parse", "HEAD"])
    };
    let amend = |dir: &Path| {
        git(
            dir,
            &["commit", "-q", "--amend", "--allow-empty", "-m", "new"],
        )
    };
    let note = |name: &str, commit: &str| {
        let git_dir = owner.join(".git/worktrees").join(name);
        fs::write(git_dir.join("CLAUDE_BASE"), commit).unwrap();
    };
    for name in ["amended", "noted", "detached", "unknown", "text"] {
        linked(&owner, &path(name), name);
    }
    // The reflog of the branch stays, and so do those of the owner.
    let amended = commit(&path("amended"), "old");
    amend(&path("amended"));
    commit(&owner, "old");
    amend(&owner);
    for change in ["one", "two"] {
        fs::write(owner.join("tracked"), change).unwrap();
        git(&owner, &["stash"]);
    }
    note("noted", &git(&owner, &["rev-parse", "HEAD"]));
    note("text", "my notes\n");
    // These commits are in no other reflog.
    git(&path("detached"), &["checkout", "-q", "--detach"]);
    commit(&path("detached"), "nowhere else");
    git(&path("detached"), &["checkout", "-q", "detached"]);
    let tree = "HEAD^{tree}";
    note(
        "unknown",
        &git(&owner, &["commit-tree", "-m", "lost", tree]),
    );

    run_ok("clean", temp.path(), ANY_AGE);
    for (name, stays) in [
        ("amended", false),
        ("noted", false),
        ("detached", true),
        ("unknown", true),
        ("text", true),
    ] {
        assert_eq!(path(name).exists(), stays, "{name}");
    }
    assert_eq!(git(&owner, &["rev-parse", "amended@{1}"]), amended);
}

#[cfg(unix)]
#[test]
fn changes_that_the_configuration_hides_from_git_keep_the_checkout() {
    let temp = tempdir().unwrap();
    let owner = temp.path().join("main");
    repo(&owner);
    for (key, value) in [
        ("core.ignoreCase", "true"),
        ("core.checkStat", "minimal"),
        ("core.trustctime", "false"),
    ] {
        git(&owner, &["config", key, value]);
    }
    let (same, case) = (temp.path().join("same"), temp.path().join("case"));
    linked(&owner, &same, "same");
    linked(&owner, &case, "case");
    age_tree(&owner, &same, "same");
    git(&same, &["update-index", "--refresh"]);
    // The status of the file changes in another second.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(same.join("tracked"), "edit").unwrap();
    age_tree(&owner, &same, "same");
    // Another file only where names differ in case, as on Linux.
    fs::write(case.join("Tracked"), "mine").unwrap();
    run_ok("clean", temp.path(), ANY_AGE);
    assert!(same.exists() && case.exists());
}

#[cfg(unix)]
#[test]
fn a_worktree_does_not_look_recent_because_its_outputs_were_cleaned() {
    let temp = tempdir().unwrap();
    let owner = cargo_owner(temp.path());
    let checkout = temp.path().join("topic");
    linked(&owner, &checkout, "topic");
    target(&checkout);
    crate::common::age(temp.path(), 30);
    run_ok("clean", temp.path(), DEFAULT_AGE);
    assert!(checkout.exists() && !checkout.join("target").exists());
    run_ok("clean", temp.path(), DEFAULT_AGE);
    assert!(!checkout.exists());
}
