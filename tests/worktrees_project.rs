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
fn invocation(root: &Path, clean: bool, days: u32) -> Vec<String> {
    let mut args = vec![
        "worktrees".into(),
        root.to_str().unwrap().into(),
        "--older-than-days".into(),
        days.to_string(),
    ];
    if clean {
        args.push("--clean".into());
    }
    args
}
fn strings(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}
fn age_tree(owner: &Path, checkout: &Path) {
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
        owner.join(".git/logs/refs/heads/topic"),
        owner.join(".git/refs/heads/topic"),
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
fn read_only_then_clean_external_linked_tree_and_keep_branch() {
    let temp = tempdir().unwrap();
    let owner = temp.path().join("project");
    let external = temp.path().join("external-worktree");
    repo(&owner);
    linked(&owner, &external, "topic");
    age_tree(&owner, &external);
    let args = invocation(&owner, false, 30);
    let (ok, output) = run(&owner, &strings(&args));
    assert!(ok, "{output}");
    assert!(output.contains("WORKTREE") && external.exists(), "{output}");
    let args = invocation(&owner, true, 30);
    let (ok, output) = run(&owner, &strings(&args));
    assert!(ok, "{output}");
    assert!(output.contains("REMOVED"), "{output}");
    assert!(!external.exists());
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
    for p in [&current, &dirty, &ignored, &locked, &marker, &nested] {
        age_tree(&owner, p);
    }
    let args = invocation(&owner, true, 30);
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
    let args = invocation(&owner, true, 30);
    let (ok, output) = run(&owner, &strings(&args));
    assert!(ok, "{output}");
    assert!(checkout.exists() && owner.exists());
}
