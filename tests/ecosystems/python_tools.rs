//! Python manager evidence reviewed alongside tool-specific recognition.
//! The CLI integration verifies the externally visible candidate behavior.
use crate::common::{candidates, clean, git, write};
use md5::{Digest, Md5};
use std::{fs, path::Path};
use tempfile::tempdir;

fn tox_info(path: &std::path::Path, value: &str) {
    fs::write(path.join(".tox-info.json"), value).unwrap();
}

#[test]
fn cleans_tox_and_nox_environments_and_preserves_generic_virtualenvs() {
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
    write(&nox_env.join("tmp/result.whl"), "");
    let sibling = tox.join("ordinary-venv");
    fs::create_dir_all(&sibling).unwrap();
    fs::write(sibling.join("pyvenv.cfg"), "").unwrap();
    clean(&tox);
    assert!(tox_env.exists());
    clean(&project);
    assert!(!tox_env.exists());
    assert!(sibling.is_dir());

    assert!(nox_env.is_dir(), "its session left something in tmp");
    fs::remove_file(nox_env.join("tmp/result.whl")).unwrap();
    clean(&nox);
    assert!(nox_env.is_dir());
    clean(&project);
    assert!(!nox_env.exists());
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
    clean(&project);
    assert!(env.exists());
}

#[test]
fn tox_uv_environments_configured_in_pyproject_are_cleaned() {
    let temp = tempdir().unwrap();
    let project = temp.path().join("project");
    let env = project.join(".tox/py");
    fs::create_dir_all(&env).unwrap();
    fs::write(env.join("pyvenv.cfg"), "").unwrap();
    // tox-uv records no interpreter path.
    tox_info(&env, r#"{"ToxEnv":{"name":"py","type":"UvVenvRunner"}}"#);

    // Near misses: a pyproject without [tool.tox], and a mismatched env name.
    fs::write(
        project.join("pyproject.toml"),
        "[project]\nname = \"demo\"\n",
    )
    .unwrap();
    clean(&project);
    assert!(env.exists());
    fs::write(
        project.join("pyproject.toml"),
        "[project]\nname = \"demo\"\n\n[tool.tox]\nenv_list = [\"py\"]\n",
    )
    .unwrap();
    tox_info(&env, r#"{"ToxEnv":{"name":"other","type":"UvVenvRunner"}}"#);
    clean(&project);
    assert!(env.exists());

    tox_info(&env, r#"{"ToxEnv":{"name":"py","type":"UvVenvRunner"}}"#);
    clean(&project);
    assert!(!env.exists());
}

#[test]
fn snakemake_environments_must_match_their_name_and_place() {
    let temp = tempdir().unwrap();
    let project = temp.path().canonicalize().unwrap().join("project");
    let envs = project.join(".snakemake/conda");
    let install = |spec: &str, post_deploy: &str| {
        let requested = Md5::new()
            .chain_update(envs.to_str().unwrap())
            .chain_update(post_deploy)
            .chain_update(spec);
        let name = format!("{:x}_", requested.finalize());
        write(&envs.join(&name).join("conda-meta/history"), "");
        write(&envs.join(format!("{name}.yaml")), spec);
        envs.join(name)
    };
    let plain = install("dependencies: [sqlite]\n", "");
    let scripted = install("dependencies: [nodejs]\n", "npm install -g x\n");
    clean(&project);
    assert!(plain.exists());
    write(&project.join("workflow/Snakefile"), "");
    let variables = plain.join("conda-meta/state");
    write(&variables, r#"{"env_vars":{"TOKEN":"1"}}"#);
    clean(&project);
    assert!(plain.exists());
    fs::remove_file(variables).unwrap();
    clean(&project);
    assert!(!plain.exists() && scripted.exists());

    let moved = temp.path().join("moved");
    install("dependencies: [sqlite]\n", "");
    fs::rename(&project, &moved).unwrap();
    assert!(candidates(&moved).is_empty());
}

#[test]
fn pyinstaller_builds_go_with_the_spec_file_of_their_name() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let build = root.join("build/app");
    write(&build.join("xref-app.html"), "");
    write(&build.join("Analysis-00.toc"), "");
    let warnings = build.join("warn-app.txt");
    let text = "\nThis file lists modules PyInstaller was not able to find. This";
    write(&warnings, text);
    write(&root.join("dist/app"), "");
    write(&root.join("other.spec"), "");
    assert!(candidates(root).is_empty());
    write(&root.join("app.spec"), "");
    assert_eq!(candidates(root), [Path::new("build/app")]);
    write(&warnings, "");
    assert!(candidates(root).is_empty());
}

#[test]
fn a_dbt_target_with_a_database_stays() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write(&root.join("dbt_project.yml"), "");
    write(&root.join("target/run/demo/models/a.sql"), "");
    write(&root.join("target/manifest.json"), "{}");
    assert!(candidates(root).is_empty());
    let manifest = r#"{"metadata": {"dbt_schema_version": "https://schemas.getdbt.com/dbt/manifest/v12.json"}}"#;
    write(&root.join("target/manifest.json"), manifest);
    assert_eq!(candidates(root), [Path::new("target")]);
    write(&root.join("target/dev.duckdb"), "");
    assert!(candidates(root).is_empty());
}

#[test]
fn c_from_cython_goes_only_from_a_repository_that_ignores_it() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let text = format!("/* Generated by Cython 3.3.2 */\n{}", " ".repeat(1 << 16));
    for (source, output) in [
        ("a.pyx", "a.c"),
        ("b.py", "b.cpp"),
        ("tracked.pyx", "tracked.c"),
        ("other.pyx", "mine.c"),
        ("third-party/shipped.pyx", "third-party/shipped.c"),
    ] {
        write(&root.join(source), "");
        write(&root.join(output), &text);
    }
    write(&root.join("third-party/PKG-INFO"), "");
    write(&root.join("mine.pyx"), "");
    write(&root.join("mine.c"), text.replace("Generated", "Adapted"));
    // A released source archive has no Git repository.
    assert!(candidates(root).is_empty());
    git(root, &["init"]);
    git(root, &["add", "tracked.c"]);
    write(&root.join(".gitignore"), "*.c\n");
    let found = || {
        let mut found = candidates(root);
        found.sort();
        found
    };
    assert_eq!(found(), [Path::new("a.c")]);
    write(&root.join(".gitignore"), "*.c*\n");
    assert_eq!(found(), [Path::new("a.c"), Path::new("b.cpp")]);
}

#[test]
fn the_build_directory_of_setuptools_holds_only_what_it_names() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write(&root.join("build/lib/a.py"), "");
    write(&root.join("setup.py"), "");
    assert!(candidates(root).is_empty());
    for name in ["bdist.macosx-11.0-arm64", "temp.linux-x86_64-cpython-313"] {
        write(&root.join("build").join(name).join("a.o"), "");
    }
    assert_eq!(candidates(root), [Path::new("build")]);
    for foreign in ["__editable__.a-1.0-py3-none-any", "lib.old", "notes"] {
        write(&root.join("build").join(foreign).join("a.py"), "");
        assert!(candidates(root).is_empty(), "{foreign}");
        fs::remove_dir_all(root.join("build").join(foreign)).unwrap();
    }
    fs::remove_file(root.join("setup.py")).unwrap();
    assert!(candidates(root).is_empty());
}

#[test]
fn a_coverage_report_goes_only_while_the_data_of_that_run_is_there() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let report = root.join("htmlcov");
    write(&report.join(".gitignore"), "# Created by coverage.py\n*\n");
    write(&report.join("status.json"), "{}");
    write(&report.join("index.html"), "");
    assert!(candidates(root).is_empty());
    let data = root.join(".coverage");
    write(&data, "SQLite format 3\0");
    let age = |seconds| {
        let time = std::time::SystemTime::now() - std::time::Duration::from_secs(seconds);
        fs::File::options()
            .write(true)
            .open(&data)
            .unwrap()
            .set_modified(time)
            .unwrap();
    };
    age(60);
    assert_eq!(candidates(root), [Path::new("htmlcov")]);
    write(&report.join("notes.txt"), "");
    assert!(candidates(root).is_empty());
    fs::remove_file(report.join("notes.txt")).unwrap();
    // The tests ran again, without a report.
    age(0);
    assert!(candidates(root).is_empty());
}
