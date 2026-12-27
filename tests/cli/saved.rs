//! The installed versions that `clean` saves before it deletes an environment.

use crate::common::{bin, candidates, clean, ok, run, write};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tempfile::tempdir;

fn virtualenv(project: &Path) {
    write(&project.join("requirements.txt"), "flask\n");
    let config = "home = /usr/bin\nversion_info = 3.11.4.final.0\n";
    write(&project.join(".venv/pyvenv.cfg"), config);
}

/// An npm install without a lockfile, which records `packages`.
fn install(project: &Path, packages: &str) {
    write(
        &project.join("package.json"),
        r#"{"dependencies":{"ms":"*"}}"#,
    );
    write(&project.join("node_modules/ms/index.js"), "x");
    write(&project.join("node_modules/@a/b/index.js"), "x");
    let lock = format!(r#"{{"packages":{{{packages}}}}}"#);
    write(&project.join("node_modules/.package-lock.json"), lock);
}

const PACKAGES: &str = r#""node_modules/ms":{"resolved":"https://x.org/ms","dependencies":{"@a/b":"*"}},
"node_modules/@a/b":{"resolved":"https://x.org/b"}"#;

/// The lists of versions that `clean` saved in `root`.
fn lists(root: &Path) -> Vec<PathBuf> {
    let saved = fs::read_dir(root.join(".buildshed/saved")).unwrap();
    saved.map(|entry| entry.unwrap().path()).collect()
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
    write(&site.join("my-python-lib-1.0-py3.11.egg-info"), "");
    write(&site.join("a-pyc-2.0.egg-info"), "");
    write(&site.join("dev.egg-link"), "/me/dev");
    #[cfg(unix)]
    fs::create_dir(site.join("a\n-r b-1.dist-info")).unwrap();
    clean(&old);
    let [saved] = &*lists(&old) else { panic!() };
    let list = fs::read_to_string(saved).unwrap();
    let (comments, packages): (Vec<_>, Vec<_>) =
        list.lines().partition(|line| line.starts_with('#'));
    assert_eq!(
        packages,
        [
            "Flask==2.2.2",
            "a-pyc==2.0",
            "idna @ git+https://x.org/idna@ab12",
            "my-python-lib==1.0",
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
    assert_eq!(fs::read_to_string(saved).unwrap(), list);
    fs::remove_file(saved).unwrap();
    // The same list is saved once, and again if a full disk cut it short.
    let [saved] = &*lists(&old) else { panic!() };
    let list = fs::read(saved).unwrap();
    for text in [&*list, b""] {
        fs::write(saved, text).unwrap();
        virtualenv(&old.join("ml"));
        clean(&old);
        assert_eq!(lists(&old), [&**saved]);
        assert_eq!(fs::read(saved).unwrap(), list);
    }
    fs::rename(&old, &root).unwrap();
    let [saved] = &*lists(&root) else { panic!() };
    let name = saved.file_name().unwrap().to_str().unwrap();
    assert!(name.ends_with("-ml-.venv.txt"));
    let report = ok(bin().arg("restore").arg(&root));
    assert!(report.starts_with("REINSTALL "), "{report}");
    #[cfg(unix)]
    {
        let root = root.to_str().unwrap().replace('\'', r"'\''");
        let expected = format!(
            "REINSTALL \"ml/.venv\"  [the versions it had]\n\
             \x20         python3.11 -m venv '{root}/ml/.venv'\n\
             \x20         '{root}/ml/.venv/bin/python' -m pip install --no-deps \
             -r '{root}/.buildshed/saved/{name}'\n"
        );
        assert_eq!(report, expected);
    }
    // One that is cut short or changed, or is not where it was saved, is no list to install.
    let list = fs::read(saved).unwrap();
    let damaged = || {
        let output = bin().arg("restore").arg(&root).output().unwrap();
        let report = String::from_utf8(output.stdout).unwrap();
        assert!(!output.status.success() && !report.contains("REINSTALL"));
        assert!(report.starts_with("DAMAGED ") && report.contains("REBUILD "));
    };
    let longer = [&list, &b"six==1.0\n"[..]].concat();
    for other in [&[], &list[..list.len() - 1], &longer] {
        fs::write(saved, other).unwrap();
        damaged();
    }
    #[cfg(unix)]
    {
        fs::write(root.join("list"), list).unwrap();
        fs::remove_file(saved).unwrap();
        std::os::unix::fs::symlink(root.join("list"), saved).unwrap();
        damaged();
    }
}

#[test]
fn a_virtualenv_without_a_manifest_goes_only_if_its_list_restores_all_of_it() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let venv = root.join("env");
    let site = venv.join("lib/python3.11/site-packages");
    let info = site.join("ms-1.0.dist-info");
    let record = "ms/__init__.py,sha256=x,1\n../../../bin/ms,sha256=x,1\n\"ms/a,b.txt\",,\n\
                  ms-1.0.dist-info/INSTALLER,,\nms-1.0.dist-info/RECORD,,\n";
    let config = "home = /usr/bin\nversion = 3.11.4\n";
    for (file, text) in [
        ("env/pyvenv.cfg", config),
        ("env/bin/python3.11", ""),
        ("env/bin/activate", "hash -r\n"),
        ("env/bin/ms", ""),
    ] {
        write(&root.join(file), text);
    }
    write(&info.join("INSTALLER"), "pip\n");
    write(&info.join("RECORD"), record);
    write(&site.join("ms/__init__.py"), "");
    write(&site.join("ms/a,b.txt"), "");
    write(&site.join("ms/__pycache__/__init__.cpython-311.pyc"), "");
    let offered = || candidates(root) == [Path::new("env")];
    assert!(!offered(), "no Python code beside it");
    write(&root.join("plot.py"), "");
    assert!(offered());

    for by_hand in [
        "bin/mine",
        "bin/activate.local",
        "bin/python-mine",
        "lib/notes.txt",
        "lib/python3.11/site-packages/mine.pth",
        "lib/python3.11/site-packages/ms/mine.py",
        "lib/python3.11/site-packages/ms/__pycache__/mine.cpython-311.pyc",
        "lib/python3.11/site-packages/ms/__pycache__/notes",
        // By an old pip, from a URL or directory, and one of another index.
        "lib/python3.11/site-packages/old-1.0-py3.11.egg-info",
        "lib/python3.11/site-packages/ms-1.0.dist-info/direct_url.json",
    ] {
        write(&venv.join(by_hand), "{}");
        assert!(!offered(), "{by_hand}");
        fs::remove_file(venv.join(by_hand)).unwrap();
    }
    for (file, changed, original) in [
        (&venv.join("pyvenv.cfg"), "version = 3.8.1\n", config),
        (
            &venv.join("pyvenv.cfg"),
            "version = 3.11.4\ninclude-system-site-packages = true\n",
            config,
        ),
        (&venv.join("bin/activate"), "hash -r\nexport KEY=1\n", ""),
        (&info.join("INSTALLER"), "conda", "pip"),
        (&info.join("RECORD"), "", record),
    ] {
        write(file, changed);
        assert!(!offered(), "{changed}");
        write(file, original);
    }
    let local = site.join("ms-1.0+cu118.dist-info");
    fs::rename(&info, &local).unwrap();
    assert!(!offered());
    fs::rename(&local, &info).unwrap();
    clean(root);
    assert!(!venv.exists());
    let report = ok(bin().arg("restore").arg(root));
    assert!(
        report.starts_with("REINSTALL \"env\"  [the versions it had]"),
        "{report}"
    );
}

#[test]
fn a_conda_environment_goes_only_if_its_list_restores_all_of_it() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let env = root.join("env");
    let site = "lib/python3.12/site-packages";
    let record = |name: &str, channel: &str, files: &[&str]| {
        let url = format!("{channel}/noarch/{name}-3.12.1-h1_0.conda");
        let files: Vec<_> = files.iter().map(|file| format!("{file:?}")).collect();
        let json = format!(
            r#"{{"name":"{name}","version":"3.12.1","build":"h1_0","url":"{url}","files":[{}]}}"#,
            files.join(",")
        );
        write(
            &env.join(format!("conda-meta/{name}-3.12.1-h1_0.json")),
            json,
        );
    };
    let forge = "https://conda.anaconda.org/conda-forge";
    let main = "https://repo.anaconda.com/pkgs/main";
    // One of Conda's own packages, without an `INSTALLER`.
    let wheel = format!("{site}/wheel-1.dist-info/METADATA");
    record("python", main, &["bin/python3.12", &wheel]);
    record("_openmp_mutex", forge, &[]);
    for file in ["conda-meta/history", "bin/python3.12", &wheel] {
        write(&env.join(file), "");
    }
    let info = env.join(site).join("ms-1.0.dist-info");
    write(&info.join("INSTALLER"), "pip\n");
    write(
        &info.join("RECORD"),
        "ms-1.0.dist-info/INSTALLER,,\nms-1.0.dist-info/RECORD,,\n",
    );
    let offered = || candidates(&root) == [Path::new("env")];
    assert!(!offered(), "no project beside it");
    write(&root.join("environment.yml"), "dependencies: [python]\n");
    assert!(offered());

    for by_hand in [
        "notes.txt",
        "conda-meta/state",
        "conda-meta/pinned",
        "etc/conda/activate.d/key.sh",
        &format!("{site}/mine.py"),
        &format!("{site}/ms-1.0.dist-info/direct_url.json"),
    ] {
        write(&env.join(by_hand), "{}");
        assert!(!offered(), "{by_hand}");
        fs::remove_file(env.join(by_hand)).unwrap();
    }
    for channel in [
        "https://conda.example.org/ours",
        "https://conda.anaconda.org/ours",
        "file:///me/channel",
    ] {
        record("_openmp_mutex", channel, &[]);
        assert!(!offered(), "{channel}");
    }
    record("_openmp_mutex", forge, &[]);
    clean(&root);
    assert!(!env.exists());
    let list = fs::read_to_string(&lists(&root)[0]).unwrap();
    let (first, list) = list.split_once('\n').unwrap();
    assert!(first.starts_with("# Conda on "));
    let expected = format!(
        "channels:\n  - {forge}\n  - {main}\ndependencies:\n\
         \x20 - {forge}::_openmp_mutex=3.12.1=h1_0\n\
         \x20 - {main}::python=3.12.1=h1_0\n\
         \x20 - pip:\n    - ms==1.0\n"
    );
    assert_eq!(list, expected);
    let report = ok(bin().arg("restore").arg(&root));
    assert!(report.contains("conda env create --prefix "), "{report}");
}

#[test]
fn an_npm_install_without_a_lockfile_goes_only_if_its_record_is_current() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let modules = root.join("web/node_modules");
    write(&root.join("web/dist/b.tgz"), "");
    for change in [
        // Missing, from an archive in an output, and put there by hand.
        r#""node_modules/ms/node_modules/@a/b":{}"#,
        r#""node_modules/@a/b":{"resolved":"file:dist/b.tgz"}"#,
        r#""node_modules/@a/b":{}"#,
        // npm would not install again what only itself or an optional peer asks for.
        r#""node_modules/ms":{"resolved":"https://x.org/ms"},
"node_modules/@a/b":{"resolved":"https://x.org/b","dependencies":{"@a/b":"*"}}"#,
        r#""node_modules/ms":{"resolved":"https://x.org/ms","peerDependencies":{"@a/b":"*"},
"peerDependenciesMeta":{"@a/b":{"optional":true}}}"#,
    ] {
        install(&root.join("web"), &format!("{PACKAGES},{change}"));
        assert!(candidates(&root).is_empty(), "{change}");
    }
    // `ms` has its own, so nothing asks for the other.
    write(&modules.join("ms/node_modules/@a/b/index.js"), "x");
    let nested = r#""node_modules/ms/node_modules/@a/b":{"resolved":"https://x.org/b1"}"#;
    install(&root.join("web"), &format!("{PACKAGES},{nested}"));
    assert!(candidates(&root).is_empty());
    fs::remove_dir_all(&modules).unwrap();
    #[cfg(unix)]
    for (target, record) in [
        ("../package.json", ""),
        (
            "../lib",
            r#","lib":{},"node_modules/link":{"resolved":"lib","link":true}"#,
        ),
    ] {
        fs::create_dir_all(root.join("web/lib")).unwrap();
        fs::create_dir(&modules).unwrap();
        std::os::unix::fs::symlink(target, modules.join("link")).unwrap();
        install(&root.join("web"), &format!("{PACKAGES}{record}"));
        assert!(candidates(&root).is_empty(), "{target}");
        fs::remove_dir_all(&modules).unwrap();
    }
    for unlisted in ["other/index.js", ".pnpm_patches/ms/index.js", "notes.txt"] {
        write(&modules.join(unlisted), "");
        install(&root.join("web"), PACKAGES);
        assert!(candidates(&root).is_empty(), "{unlisted}");
        fs::remove_dir_all(&modules).unwrap();
    }
    write(&modules.join(".cache/tool/x"), "");
    install(&root.join("web"), PACKAGES);
    write(&root.join("web/yarn.lock"), "");
    assert!(candidates(&root).is_empty());
    fs::remove_file(root.join("web/yarn.lock")).unwrap();
    install(&root.join("web"), PACKAGES);
    assert_eq!(candidates(&root).len(), 1);
    let lock = modules.join(".package-lock.json");
    let set_time = |time| {
        let file = fs::File::options().append(true).open(&lock).unwrap();
        file.set_modified(time).unwrap();
    };
    set_time(SystemTime::now() - Duration::from_secs(60));
    assert!(candidates(&root).is_empty());
    set_time(SystemTime::now());

    let expected = fs::read(&lock).unwrap();
    clean(&root);
    assert!(!modules.exists());
    let [saved] = &*lists(&root) else { panic!() };
    assert_eq!(fs::read(saved).unwrap(), expected);
    let report = ok(bin().arg("restore").arg(&root));
    #[cfg(unix)]
    {
        let root = root.display();
        let saved = saved.display();
        let copy = format!("cp '{saved}' '{root}/web/package-lock.json'");
        assert!(report.contains(&copy), "{report}");
        let install = format!("npm --prefix '{root}/web' install --package-lock=true\n");
        assert!(report.ends_with(&install), "{report}");
    }
    assert!(report.starts_with("REINSTALL "), "{report}");
    fs::write(saved, &expected[..expected.len() - 1]).unwrap();
    let output = bin().arg("restore").arg(&root).output().unwrap();
    assert!(!output.status.success() && output.stdout.starts_with(b"DAMAGED "));
    fs::write(saved, expected).unwrap();
    // A lockfile written since is not for a command to replace.
    write(&root.join("web/package-lock.json"), "{}");
    let report = ok(bin().arg("restore").arg(&root));
    assert!(report.contains("[had the versions in "), "{report}");
}

#[cfg(unix)]
#[test]
fn a_local_package_must_lie_in_the_project() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let asked = r#""dependencies":{"ms":"*","c":"file:packages/c"}"#;
    let workspace = |patterns| format!(r#""dependencies":{{"ms":"*"}},"workspaces":{patterns}"#);
    for (target, manifest, expected) in [
        ("web/packages/c", asked, 1),
        ("elsewhere/c", asked, 0),
        ("web/packages/c", &workspace(r#"["./packages/*"]"#), 1),
        (
            "web/packages/c",
            &workspace(r#"{"packages":["packages/c/"]}"#),
            1,
        ),
        // A link that nothing asks for.
        ("web/packages/c", &workspace(r#"["apps/*"]"#), 0),
        (
            "web/packages/c",
            &workspace(r#"["packages/*","!packages/c"]"#),
            0,
        ),
    ] {
        let _ = fs::remove_dir_all(root.join("web"));
        fs::create_dir_all(root.join(target)).unwrap();
        let web = root.join("web");
        fs::create_dir_all(web.join("node_modules")).unwrap();
        std::os::unix::fs::symlink(root.join(target), web.join("node_modules/c")).unwrap();
        let link = r#""node_modules/c":{"resolved":"packages/c","link":true},"packages/c":{}"#;
        install(&web, &format!("{PACKAGES},{link}"));
        write(&web.join("package.json"), format!("{{{manifest}}}"));
        assert_eq!(candidates(&root).len(), expected, "{target} {manifest}");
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

    // Whether this package came from an index cannot be told.
    #[cfg(unix)]
    {
        fs::remove_file(root.join(".buildshed/saved")).unwrap();
        let site = root.join(".venv/lib/python3.11/site-packages");
        fs::create_dir_all(&site).unwrap();
        std::os::unix::fs::symlink("a-1.dist-info", site.join("a-1.dist-info")).unwrap();
        assert!(!run("clean", root, &[]).status.success());
        assert!(root.join(".venv").exists());
    }
}
