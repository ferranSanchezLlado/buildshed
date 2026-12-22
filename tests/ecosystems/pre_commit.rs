//! CLI coverage for the cache layout and install state emitted by pre-commit.

use crate::common::{buildshed, clean, git, ok};
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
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
    fs::write(kept.join(".buildshedkeep"), "").unwrap();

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

    clean(&project);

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
fn requires_a_project_config_in_scope() {
    let temp = tempdir().unwrap();
    let project = project(&temp.path().join("project"));
    let cache = project.join("hook-cache");
    let (_, repo) = store(&project, &cache);
    let node = installed(&repo, "node_env-24.0.0");

    clean(&cache);
    assert!(node.is_dir());
    fs::remove_file(project.join(CONFIG)).unwrap();
    clean(&project);
    assert!(node.is_dir());
    fs::write(project.join(CONFIG), "repos: []\n").unwrap();
    clean(&project);
    assert!(!node.exists());
}

#[test]
fn preserves_the_default_home_store_and_shared_stores() {
    let temp = tempdir().unwrap();
    let home = project(&temp.path().join("home"));
    let cache = home.join(".cache/pre-commit");
    let (_, repo) = store(&home, &cache);
    let default_hook = installed(&repo, "py_env-python3.14");
    ok(buildshed("clean", &home, &[])
        .env("HOME", &home)
        .env("USERPROFILE", &home));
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
    clean(&home);
    assert!(shared_hook.is_dir());
}

#[test]
fn nested_git_checkout_still_protects_unignored_environments() {
    let temp = tempdir().unwrap();
    let project = project(&temp.path().join("project"));
    let cache = project.join("hook-cache");
    let (_, repo) = store(&project, &cache);
    git(&repo, &["init", "--template="]);
    let python = installed(&repo, "py_env-python3.14");
    let node = installed(&repo, "node_env-system");
    fs::write(repo.join(".gitignore"), "/node_env-system/\n").unwrap();

    clean(&project);

    assert!(python.is_dir());
    assert!(!node.exists());
    assert!(repo.join(".git").is_dir());
    assert!(repo.join(".gitignore").is_file());
}
