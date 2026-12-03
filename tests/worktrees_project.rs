use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn git(path: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(path)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
fn repo(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-qb", "main"]);
    git(path, &["config", "user.name", "Test"]);
    git(path, &["config", "user.email", "test@example.com"]);
    fs::write(path.join("tracked"), "base").unwrap();
    git(path, &["add", "tracked"]);
    git(path, &["commit", "-qm", "base"]);
}
fn linked(owner: &Path, path: &Path, branch: &str) {
    git(
        owner,
        &["worktree", "add", "-qb", branch, path.to_str().unwrap()],
    );
}
fn run(cwd: &Path, args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}
fn invocation(root: &Path, action: &str, days: Option<u32>) -> Vec<String> {
    let mut args = vec![action.into(), root.to_str().unwrap().into()];
    if let Some(days) = days {
        args.extend(["--older-than-days".into(), days.to_string()]);
    }
    args
}
fn strings(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}
fn age_tree(owner: &Path, checkout: &Path, branch: &str) {
    // Test-only aging of the linked tree and its per-worktree metadata.
    let output = Command::new("git")
        .current_dir(checkout)
        .args(["rev-parse", "--absolute-git-dir"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let gitdir = Path::new(std::str::from_utf8(&output.stdout).unwrap().trim());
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
    let args = invocation(&root, "scan", None);
    let (ok, output) = run(&owner, &strings(&args));
    assert!(ok, "{output}");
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
    let mut args = invocation(&root, "scan", None);
    args.push("--json".into());
    let (ok, output) = run(&owner, &strings(&args));
    assert!(ok, "{output}");
    let rows: Vec<serde_json::Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(rows.iter().any(|row| row["type"] == "worktree"
        && row["branch"] == "topic"
        && row["path"]["text"] == external_canonical.to_str().unwrap()));
    assert_eq!(rows.last().unwrap()["candidates"], 2);
    let args = invocation(&root, "clean", None);
    let (ok, output) = run(&owner, &strings(&args));
    assert!(ok, "{output}");
    assert!(output.contains("Deleted 2 outputs"), "{output}");
    assert!(!external.exists() && !inside.exists());
    let branch = Command::new("git")
        .current_dir(&owner)
        .args(["show-ref", "--verify", "refs/heads/topic"])
        .status()
        .unwrap();
    assert!(branch.success());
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
    fs::write(owner.join(".git/info/exclude"), "untracked\n").unwrap();
    for (p, b) in [
        (&current, "current"),
        (&dirty, "dirty"),
        (&ignored, "ignored"),
        (&locked, "locked"),
        (&marker, "marker"),
        (&nested, "nested"),
    ] {
        linked(&owner, p, b);
    }
    fs::write(dirty.join("tracked"), "dirty").unwrap();
    fs::write(ignored.join("untracked"), "ignored").unwrap();
    git(&owner, &["worktree", "lock", locked.to_str().unwrap()]);
    fs::write(marker.join(".purgokeep"), "").unwrap();
    fs::create_dir(nested.join("vendor")).unwrap();
    git(&nested, &["init", "vendor"]);
    for (p, branch) in [
        (&current, "current"),
        (&dirty, "dirty"),
        (&ignored, "ignored"),
        (&locked, "locked"),
        (&marker, "marker"),
        (&nested, "nested"),
    ] {
        age_tree(&owner, p, branch);
    }
    let args = invocation(&owner, "clean", None);
    let (ok, output) = run(&current, &strings(&args));
    assert!(ok, "{output}");
    for p in [&current, &dirty, &ignored, &locked, &marker, &nested] {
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
    let args = invocation(&owner, "clean", None);
    let (ok, output) = run(&owner, &strings(&args));
    assert!(ok, "{output}");
    assert!(checkout.exists() && owner.exists());
    let args = invocation(&owner, "clean", Some(0));
    let (ok, output) = run(&owner, &strings(&args));
    assert!(ok, "{output}");
    assert!(!checkout.exists() && owner.exists());
}

fn target(project: &Path) {
    fs::create_dir_all(project.join("target")).unwrap();
    fs::write(project.join("Cargo.toml"), "").unwrap();
    fs::write(project.join("target/.rustc_info.json"), "{}").unwrap();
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
    let args = invocation(&root, "clean", Some(0));
    let (ok, output) = run(temp.path(), &strings(&args));
    assert!(ok, "{output}");
    assert!(linked_path.join("target").exists());
    assert!(broken.join("target").exists());
    assert!(corrupt_index.join("target").exists());
    assert!(!healthy.join("target").exists(), "{output}");
    // Explicitly targeting a verified linked project permits its ordinary cleanup.
    let args = invocation(&linked_path, "clean", Some(0));
    let (ok, output) = run(temp.path(), &strings(&args));
    assert!(ok && !linked_path.join("target").exists(), "{output}");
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
    let args = invocation(&root, "clean", None);
    let (ok, output) = run(temp.path(), &strings(&args));
    assert!(ok && sibling.exists(), "{output}");

    // A copied pointer to a known worktree does not establish ownership.
    let fake = root.join("fake");
    fs::create_dir(&fake).unwrap();
    fs::copy(requested.join(".git"), fake.join(".git")).unwrap();
    let args = invocation(&fake, "clean", None);
    let (ok, output) = run(temp.path(), &strings(&args));
    assert!(ok && sibling.exists(), "{output}");

    let args = invocation(&requested, "clean", None);
    let (ok, output) = run(&requested, &strings(&args));
    assert!(ok && !sibling.exists(), "{output}");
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
    let args = invocation(&root, "clean", None);
    let (ok, output) = run(temp.path(), &strings(&args));
    assert!(ok && checkout.exists(), "{output}");
    assert!(!output.contains("WORKTREE"), "{output}");
}
