//! Python manager evidence reviewed alongside tool-specific recognition.
//! The CLI integration verifies the externally visible candidate behavior.
use std::{fs, process::Command};
use tempfile::tempdir;

fn clean(project: &std::path::Path) {
    let output = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg("clean")
        .arg(project)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn tox_info(path: &std::path::Path, value: &str) {
    fs::write(path.join(".tox-info.json"), value).unwrap();
}

#[test]
fn cleans_identified_tox_environment_and_preserves_generic_virtualenvs() {
    let temp = tempdir().unwrap();
    let project = temp.path().join("project");
    let tox = project.join(".tox");
    let tox_env = tox.join("py314");
    let nox = project.join(".nox");
    let nox_env = nox.join("tests");
    fs::create_dir_all(&tox_env).unwrap();
    fs::create_dir_all(&nox_env).unwrap();
    fs::write(project.join("tox.ini"), "[tox]\n").unwrap();
    fs::write(project.join("noxfile.py"), "").unwrap();
    fs::write(tox_env.join("pyvenv.cfg"), "").unwrap();
    tox_info(
        &tox_env,
        r#"{"ToxEnv":{"name":"py314","type":"VirtualEnvRunner"},"Python":{"executable":"python"}}"#,
    );
    fs::write(nox_env.join("pyvenv.cfg"), "").unwrap();
    let sibling = tox.join("ordinary-venv");
    fs::create_dir_all(&sibling).unwrap();
    fs::write(sibling.join("pyvenv.cfg"), "").unwrap();
    clean(&tox);
    assert!(tox_env.exists());
    clean(&project);
    assert!(!tox_env.exists());
    assert!(nox_env.is_dir());
    assert!(sibling.is_dir());
}

#[test]
fn lookalikes_without_manager_signatures_are_preserved() {
    let temp = tempdir().unwrap();
    let project = temp.path().join("project");
    let env = project.join(".tox/py314");
    fs::create_dir_all(&env).unwrap();
    fs::write(project.join("tox.ini"), "").unwrap();
    fs::write(env.join("pyvenv.cfg"), "").unwrap();
    tox_info(
        &env,
        r#"{"ToxEnv":{"name":"py314","type":"OtherRunner"},"Python":{"executable":"python"}}"#,
    );
    let nox_env = project.join(".nox/tests");
    fs::create_dir_all(&nox_env).unwrap();
    fs::write(project.join("noxfile.py"), "").unwrap();
    fs::write(nox_env.join("pyvenv.cfg"), "").unwrap();
    clean(&project);
    assert!(env.exists());
    assert!(nox_env.exists());
}
