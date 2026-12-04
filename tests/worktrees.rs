//! Exercise age-gated checkout removal against real Git worktree registrations.

use std::{fs, path::Path};
use tempfile::tempdir;

mod common;
use common::{git, jsonl, linked, ok, purgo, repo, run_ok, write};

/// Includes checkouts regardless of their last activity.
const ANY_AGE: &[&str] = &["--older-than", "0"];

/// The default cutoff, spelled out because the test helper otherwise disables it.
const DEFAULT_AGE: &[&str] = &["--older-than=7d"];

/// Runs a successful `purgo <action> <root> <flags...>` from `cwd`.
fn run_in(cwd: &Path, action: &str, root: &Path, flags: &[&str]) -> String {
    ok(purgo(action, root, flags).current_dir(cwd))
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

    run_ok("clean", &root, DEFAULT_AGE);
    assert!(checkout.exists());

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
fn dirty_staged_untracked_and_ignored_worktrees_are_preserved() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main checkout");
    repo(&main);
    fs::write(main.join(".git/info/exclude"), "ignored-file\n").unwrap();
    for (name, branch) in [
        ("dirty", "dirty"),
        ("staged", "staged"),
        ("untracked", "untracked"),
        ("ignored", "ignored"),
    ] {
        let path = root.join(name);
        linked(&main, &path, branch);
        match name {
            "dirty" => fs::write(path.join("tracked"), "changed").unwrap(),
            "staged" => {
                fs::write(path.join("tracked"), "staged").unwrap();
                git(&path, &["add", "tracked"]);
            }
            "untracked" => fs::write(path.join("new-file"), "keep").unwrap(),
            "ignored" => {
                fs::write(path.join("ignored-file"), "keep").unwrap();
                let ignored = git(
                    &path,
                    &["ls-files", "--others", "--ignored", "--exclude-standard"],
                );
                assert!(ignored.lines().any(|line| line == "ignored-file"));
            }
            _ => unreachable!(),
        }
    }
    run_ok("clean", &root, ANY_AGE);
    for name in ["dirty", "staged", "untracked", "ignored"] {
        assert!(root.join(name).exists(), "{name}");
    }
}

#[test]
fn running_from_a_linked_checkout_does_not_delete_the_current_checkout() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main");
    let current = root.join("current checkout");
    repo(&main);
    linked(&main, &current, "current-branch");

    run_in(&current, "clean", &root, ANY_AGE);
    assert!(current.exists());
    assert!(current.join("tracked").exists());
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
fn nested_untracked_repository_and_intent_to_add_index_are_preserved() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("archive");
    let main = root.join("main checkout");
    repo(&main);
    let nested_repo = root.join("nested repository");
    linked(&main, &nested_repo, "nested-temp");
    fs::create_dir(nested_repo.join("vendor")).unwrap();
    git(&nested_repo, &["init", "vendor"]);

    let flagged = root.join("intent to add");
    linked(&main, &flagged, "intent-temp");
    fs::write(flagged.join("tracked"), "intent").unwrap();
    git(&flagged, &["add", "--intent-to-add", "tracked"]);

    run_ok("clean", &root, ANY_AGE);
    assert!(nested_repo.exists());
    assert!(flagged.exists());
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
    assert_eq!(rows.last().unwrap()["candidates"], 2);
    let output = run_in(&owner, "clean", &root, DEFAULT_AGE);
    assert!(output.contains("Deleted 2 outputs"), "{output}");
    assert!(!external.exists() && !inside.exists());
    git(&owner, &["show-ref", "--verify", "refs/heads/topic"]);
}

#[test]
fn protects_current_cwd_locked_dirty_ignored_nested_marker_and_admin() {
    let temp = tempdir().unwrap();
    let owner = temp.path().join("project");
    repo(&owner);
    git(&owner, &["config", "core.excludesfile", ""]);
    let current = temp.path().join("current");
    let dirty = temp.path().join("dirty");
    let ignored = temp.path().join("ignored");
    let locked = temp.path().join("locked");
    let marker = temp.path().join("marker");
    let nested = temp.path().join("nested-admin");
    let checkouts = [
        (&current, "current"),
        (&dirty, "dirty"),
        (&ignored, "ignored"),
        (&locked, "locked"),
        (&marker, "marker"),
        (&nested, "nested"),
    ];
    fs::write(owner.join(".git/info/exclude"), "untracked\n").unwrap();
    for (p, b) in checkouts {
        linked(&owner, p, b);
    }
    fs::write(dirty.join("tracked"), "dirty").unwrap();
    fs::write(ignored.join("untracked"), "ignored").unwrap();
    git(&owner, &["worktree", "lock", locked.to_str().unwrap()]);
    fs::create_dir(marker.join("config")).unwrap();
    fs::write(marker.join("config/.purgokeep"), "").unwrap();
    git(&marker, &["add", "config/.purgokeep"]);
    git(&marker, &["commit", "-m", "keep this checkout"]);
    fs::create_dir(nested.join("vendor")).unwrap();
    git(&nested, &["init", "vendor"]);
    for (p, branch) in checkouts {
        age_tree(&owner, p, branch);
    }
    let output = run_in(&current, "clean", &owner, &["--verbose", "--older-than=7d"]);
    let expected = format!("{:?}  [keep marker]", marker.canonicalize().unwrap());
    assert!(
        output
            .lines()
            .any(|line| line.starts_with("PROTECTED") && line.ends_with(&expected)),
        "{output}"
    );
    for (p, _) in checkouts {
        assert!(p.exists(), "removed {p:?}");
    }
}

#[test]
fn recent_index_activity_exceeds_age_threshold_and_main_is_never_removed() {
    let temp = tempdir().unwrap();
    let owner = temp.path().join("project");
    let checkout = temp.path().join("recent");
    repo(&owner);
    linked(&owner, &checkout, "topic");
    run_in(&owner, "clean", &owner, DEFAULT_AGE);
    assert!(checkout.exists() && owner.exists());
    run_in(&owner, "clean", &owner, ANY_AGE);
    assert!(!checkout.exists() && owner.exists());
}

/// A Cargo output whose empty manifest matches the one committed by the owner.
fn target(project: &Path) {
    write(&project.join("Cargo.toml"), "");
    write(&project.join("target/.rustc_info.json"), "{}");
}

#[test]
fn retained_worktrees_and_malformed_repositories_block_descendant_cleanup() {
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
    assert!(linked_path.join("target").exists());
    assert!(broken.join("target").exists());
    assert!(corrupt_index.join("target").exists());
    assert!(!healthy.join("target").exists(), "{output}");
    // Explicitly targeting a verified linked project permits its ordinary cleanup.
    let output = run_in(temp.path(), "clean", &linked_path, ANY_AGE);
    assert!(!linked_path.join("target").exists(), "{output}");
}

#[test]
fn explicitly_invoked_linked_root_discovers_siblings_without_deleting_itself() {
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

    let output = run_in(&requested, "clean", &requested, DEFAULT_AGE);
    assert!(!sibling.exists(), "{output}");
    assert!(requested.join("tracked").exists());
    assert!(unrelated_sibling.exists() && owner.exists());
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
    fs::write(root.join("kept/.purgokeep"), "").unwrap();
    let output = run_in(temp.path(), "clean", &root, DEFAULT_AGE);
    assert!(checkout.exists(), "{output}");
    assert!(!output.contains("WORKTREE"), "{output}");
}
