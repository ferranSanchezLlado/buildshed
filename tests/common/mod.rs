use std::{fs, path::Path, process::Command};

pub fn git(cwd: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

pub fn repo(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-b", "main"]);
    git(path, &["config", "user.email", "test@example.com"]);
    git(path, &["config", "user.name", "Test"]);
    fs::write(path.join("tracked"), "base").unwrap();
    git(path, &["add", "tracked"]);
    git(path, &["commit", "-m", "initial"]);
}

pub fn linked(owner: &Path, path: &Path, branch: &str) {
    git(
        owner,
        &["worktree", "add", "-b", branch, path.to_str().unwrap()],
    );
}
