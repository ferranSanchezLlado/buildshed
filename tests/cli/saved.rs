//! The installed versions that `clean` saves before it deletes an environment.

use crate::common::{bin, clean, ok, run, write};
use std::{fs, path::Path};
use tempfile::tempdir;

fn virtualenv(project: &Path) {
    write(&project.join("requirements.txt"), "flask\n");
    let config = "home = /usr/bin\nversion_info = 3.11.4.final.0\n";
    write(&project.join(".venv/pyvenv.cfg"), config);
}

#[test]
fn a_moved_tree_restores_the_versions_of_a_virtualenv() {
    let tmp = tempdir().unwrap();
    let (old, root) = (tmp.path().join("old"), tmp.path().join("it's new"));
    virtualenv(&old.join("ml"));
    let site = old.join("ml/.venv/lib/python3.11/site-packages");
    let direct = |url: &str, more: &str| format!(r#"{{"url":"{url}",{more}}}"#);
    let git = |commit| format!(r#""vcs_info":{{"vcs":"git","commit_id":"{commit}"}}"#);
    for (name, origin) in [
        ("Flask-2.2.2", String::new()),
        ("torch-2.1.0+cu118", String::new()),
        ("idna-3.4", direct("https://x.org/idna", &git("ab12"))),
        (
            "tar-1",
            direct("https://x.org/t.tgz", r#""archive_info":{}"#),
        ),
        ("app-0.1", direct("file:///me/app", r#""dir_info":{}"#)),
        // None of these may reach pip.
        ("env-1", direct("https://x.org/${TOKEN}", &git("ab12"))),
        ("opt-1", direct("https://x.org/a", &git("ab --pre"))),
        ("run-1", direct("ext::sh -c id", &git("ab12"))),
        ("lines-1", direct(r"https://x.org/\n-r evil", &git("ab12"))),
        ("--pre-1", String::new()),
    ] {
        let package = site.join(format!("{name}.dist-info"));
        fs::create_dir_all(&package).unwrap();
        if !origin.is_empty() {
            fs::write(package.join("direct_url.json"), origin).unwrap();
        }
    }
    fs::create_dir(site.join("old_egg-1.0-py3.11.egg-info")).unwrap();
    write(&site.join("dev.egg-link"), "/me/dev");
    #[cfg(unix)]
    fs::create_dir(site.join("a\n-r b-1.dist-info")).unwrap();
    clean(&old);
    let saved = old.join(".buildshed/saved/1-ml-.venv.txt");
    let list = fs::read_to_string(&saved).unwrap();
    let (comments, packages): (Vec<_>, Vec<_>) =
        list.lines().partition(|line| line.starts_with('#'));
    assert_eq!(
        packages,
        [
            "Flask==2.2.2",
            "idna @ git+https://x.org/idna@ab12",
            "old_egg==1.0",
            "tar @ https://x.org/t.tgz",
            "torch==2.1.0+cu118",
        ]
    );
    assert!(comments[0].starts_with("# Python 3.11.4 on "), "{list}");
    assert!(list.contains("# not pinned: \"app-0.1\" from \"file:///me/app\"\n"));
    assert_eq!(comments.len(), if cfg!(unix) { 9 } else { 8 }, "{list}");

    // A later list never replaces an earlier one.
    virtualenv(&old.join("ml"));
    clean(&old);
    assert_eq!(fs::read_to_string(&saved).unwrap(), list);
    fs::rename(&old, &root).unwrap();
    let report = ok(bin().arg("restore").arg(&root));
    assert!(report.starts_with("REINSTALL "), "{report}");
    #[cfg(unix)]
    {
        let root = root.to_str().unwrap().replace('\'', r"'\''");
        let expected = format!(
            "REINSTALL \"ml/.venv\"  [the versions it had]\n\
             \x20         python3.11 -m venv '{root}/ml/.venv'\n\
             \x20         '{root}/ml/.venv/bin/python' -m pip install --no-deps \
             -r '{root}/.buildshed/saved/2-ml-.venv.txt'\n"
        );
        assert_eq!(report, expected);
    }
}

#[test]
fn nothing_is_deleted_if_the_versions_cannot_be_saved() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    virtualenv(root);
    write(&root.join("module.py"), "");
    write(&root.join("__pycache__/module.cpython-311.pyc"), "");
    write(&root.join(".buildshed/saved"), "");
    let output = run("clean", root, &[]);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success());
    assert!(
        stderr.contains("nothing changed: cannot save the versions"),
        "{stderr}"
    );
    assert!(root.join(".venv").exists() && root.join("__pycache__").exists());
    assert!(!root.join(".buildshed/log.jsonl").exists());
}
