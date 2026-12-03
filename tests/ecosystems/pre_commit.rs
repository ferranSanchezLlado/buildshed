//! CLI coverage for the cache layout and install state emitted by pre-commit.

use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;

const CONFIG: &str = ".pre-commit-config.yaml";
const STATE: &str = r#"{"additional_dependencies": []}"#;

fn project(path: &Path) -> PathBuf {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join(CONFIG), "repos: []\n").unwrap();
    path.canonicalize().unwrap()
}

fn store(project: &Path, path: &Path) -> (Connection, PathBuf) {
    let repo = path.join("repo93e_j14u");
    fs::create_dir_all(&repo).unwrap();
    let db = Connection::open(path.join("db.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE repos (repo TEXT NOT NULL, ref TEXT NOT NULL, path TEXT NOT NULL,
                             PRIMARY KEY (repo, ref));
         CREATE TABLE configs (path TEXT NOT NULL, PRIMARY KEY (path));",
    )
    .unwrap();
    db.execute(
        "INSERT INTO repos VALUES ('local', '1', ?1)",
        [repo.to_str().unwrap()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO configs VALUES (?1)",
        [project.join(CONFIG).to_str().unwrap()],
    )
    .unwrap();
    (db, repo)
}

fn installed(parent: &Path, name: &str) -> PathBuf {
    let output = parent.join(name);
    fs::create_dir_all(&output).unwrap();
    fs::write(output.join(".install_state_v1"), STATE).unwrap();
    fs::write(output.join(".install_state_v2"), "").unwrap();
    output
}

fn cleaner(cwd: &Path, scope: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_purgo"));
    command
        .current_dir(cwd)
        .arg("clean")
        .arg(scope)
        .env_remove("PRE_COMMIT_HOME")
        .env_remove("XDG_CACHE_HOME");
    command
}

fn clean(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn cleans_installed_environments_without_removing_repositories_or_lookalikes() {
    let temp = tempdir().unwrap();
    let project = project(&temp.path().join("project"));
    let cache = project.join("hook-cache");
    let (db, repo) = store(&project, &cache);
    drop(db);

    let python = installed(&repo, "py_env-python3.14");
    fs::write(python.join("pyvenv.cfg"), "version_info = 3.14.0.final.0\n").unwrap();
    let node = installed(&repo, "node_env-system");
    fs::write(node.join("package.json"), "{}").unwrap();
    let legacy = installed(&repo, "rustenv-default");
    fs::remove_file(legacy.join(".install_state_v2")).unwrap();
    let unknown = installed(&repo, "venv-python3.14");
    let kept = installed(&repo, "rbenv-default");
    fs::write(kept.join(".purgokeep"), "").unwrap();

    let generic = repo.join("py_env-default");
    fs::create_dir(&generic).unwrap();
    fs::copy(python.join("pyvenv.cfg"), generic.join("pyvenv.cfg")).unwrap();
    fs::write(generic.join(".install_state_v2"), "").unwrap();
    fs::write(
        generic.join(".install_state_v1"),
        r#"{"additional_dependencies":[7]}"#,
    )
    .unwrap();
    let copied = installed(&cache.join("repo79e_j14u"), "py_env-python3.14");
    fs::copy(python.join("pyvenv.cfg"), copied.join("pyvenv.cfg")).unwrap();
    fs::write(repo.join("setup.py"), "# generated setup template\n").unwrap();
    fs::write(repo.join("user-data"), "keep this\n").unwrap();
    let original_db = fs::read(cache.join("db.db")).unwrap();

    clean(cleaner(&project, &project).env("PRE_COMMIT_HOME", "hook-cache"));

    for output in [python, node, legacy] {
        assert!(!output.exists(), "did not remove {output:?}");
    }
    for output in [generic, copied, unknown, kept] {
        assert!(output.is_dir(), "removed {output:?}");
    }
    assert!(repo.join("setup.py").is_file());
    assert!(repo.join("user-data").is_file());
    assert!(project.join(CONFIG).is_file());
    assert_eq!(fs::read(cache.join("db.db")).unwrap(), original_db);
}

#[test]
fn requires_explicit_store_selection_and_in_scope_project_config() {
    let temp = tempdir().unwrap();
    let project = project(&temp.path().join("project"));
    let xdg = project.join("xdg");
    let (_, repo) = store(&project, &xdg.join("pre-commit"));
    let node = installed(&repo, "node_env-24.0.0");

    clean(&mut cleaner(&project, &project));
    clean(cleaner(&project, &project).env("PRE_COMMIT_HOME", &xdg));
    clean(
        cleaner(&project, &project)
            .env("XDG_CACHE_HOME", &xdg)
            .env("PRE_COMMIT_HOME", "override"),
    );
    clean(cleaner(&project, &xdg).env("XDG_CACHE_HOME", &xdg));
    assert!(node.is_dir());

    fs::remove_file(project.join(CONFIG)).unwrap();
    clean(cleaner(&project, &project).env("XDG_CACHE_HOME", &xdg));
    assert!(node.is_dir());
    fs::write(project.join(CONFIG), "repos: []\n").unwrap();
    clean(
        cleaner(&project, &project)
            .env("XDG_CACHE_HOME", "xdg")
            .env("PRE_COMMIT_HOME", ""),
    );
    assert!(!node.exists());
}

#[test]
fn preserves_default_home_store_even_when_explicit_and_preserves_shared_stores() {
    let temp = tempdir().unwrap();
    let home = project(&temp.path().join("home"));
    let cache = home.join(".cache/pre-commit");
    let (_, repo) = store(&home, &cache);
    let default_hook = installed(&repo, "py_env-python3.14");
    clean(
        cleaner(&home, &home)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("PRE_COMMIT_HOME", &cache),
    );
    assert!(default_hook.is_dir());

    let cache = home.join("shared-hooks");
    let other_project = project(&temp.path().join("other"));
    let (db, repo) = store(&home, &cache);
    db.execute(
        "INSERT INTO configs VALUES (?1)",
        [other_project.join(CONFIG).to_str().unwrap()],
    )
    .unwrap();
    drop(db);
    let shared_hook = installed(&repo, "node_env-system");
    clean(cleaner(&home, &home).env("PRE_COMMIT_HOME", &cache));
    assert!(shared_hook.is_dir());
}

#[test]
fn nested_git_checkout_still_protects_unignored_environments() {
    let temp = tempdir().unwrap();
    let project = project(&temp.path().join("project"));
    let cache = project.join("hook-cache");
    let (_, repo) = store(&project, &cache);
    let output = Command::new("git")
        .args(["init", "--template="])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let python = installed(&repo, "py_env-python3.14");
    let node = installed(&repo, "node_env-system");
    fs::write(repo.join(".gitignore"), "/node_env-system/\n").unwrap();

    clean(cleaner(&project, &project).env("PRE_COMMIT_HOME", &cache));

    assert!(python.is_dir());
    assert!(!node.exists());
    assert!(repo.join(".git").is_dir());
    assert!(repo.join(".gitignore").is_file());
}
