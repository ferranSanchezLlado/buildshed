//! Python virtual environments, bytecode, and tool caches; pip wheel caches
//! are in [`cache`], tool environments in [`tools`], what tools build in
//! [`build`], and pre-commit in [`pre_commit`].

pub(super) mod build;
pub(super) mod cache;
pub(super) mod pre_commit;
pub(super) mod tools;

use super::{Context, Match, any, digits, file, marker, read_text, versions};
use crate::protection::Protection;
use std::{fs, io::Read, path::Path};

const CACHEDIR_SIGNATURE: &[u8; 43] = b"Signature: 8a477f597d28d172789f06886806bc55";

/// Matches source-backed Python/tool cache directories.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    Ok(match ctx.name {
        ".pytest_cache" if has_valid_tag(ctx.output)? && file(ctx.output, "README.md") => {
            Some(Match::cache("pytest"))
        }
        "__pycache__" => bytecode(ctx)?,
        ".mypy_cache"
            if marker(
                ctx.output,
                "CACHEDIR.TAG=Signature: 8a477f597d28d172789f06886806bc55\n\
                 # This file is a cache directory tag automatically created by mypy.",
            ) =>
        {
            Some(Match::build("rerun mypy to recreate its cache"))
        }
        ".ruff_cache"
            if has_valid_tag(ctx.output)?
                // Before 0.3, only the configuration tells that it is Ruff's.
                && (marker(ctx.output, ".gitignore=# Automatically created by ruff.")
                    || any(
                        ctx.parent,
                        &["pyproject.toml", "setup.cfg", "ruff.toml", ".ruff.toml"],
                    )) =>
        {
            Some(Match::build("rerun Ruff to recreate its cache"))
        }
        _ => None,
    })
}

/// Lock and requirements files that say what a virtualenv held.
const VENV_MANIFESTS: &[&str] = &[
    "requirements.txt",
    "uv.lock",
    "poetry.lock",
    "Pipfile.lock",
    "pdm.lock",
    "pylock.toml",
];

/// Claims every virtualenv, so that nothing installed in it is mistaken for a
/// project's output, but offers only one that the project beside it describes, one in
/// `.nox`: nox itself recreates those on every run, unless told not to, or one beside
/// Python code that the list that `clean` saves restores as it is.
pub(super) fn virtualenv(ctx: &Context<'_>) -> Option<Match> {
    if !file(ctx.output, "pyvenv.cfg") {
        return None;
    }
    let nox = ctx.project(&[".nox"]);
    let nox = nox.is_some_and(|project| file(project, "noxfile.py"));
    let described = any(ctx.parent, VENV_MANIFESTS) || declares_dependencies(ctx.parent);
    let venv = Match::cache(if nox {
        "rerun nox to recreate this environment"
    } else if described {
        "recreate the virtualenv and install the project's declared dependencies"
    } else {
        "recreate the virtualenv with the versions that clean saves"
    });
    let expected = only_venv_entries(ctx.output).unwrap_or(false);
    let restorable = || {
        any(ctx.parent, &["*.py", "*.ipynb", "pyproject.toml"])
            && versions::restores_all(ctx.output) == Some(true)
    };
    Some(if !nox && !described && !(expected && restorable()) {
        venv.protected(Protection::Virtualenv)
    } else {
        venv.protected_if(!expected, Protection::UnexpectedEntry)
            .protected_if(activation_extended(ctx.output), Protection::SavedSettings)
    })
}

/// Whether anything follows the last command that `venv`, virtualenv and uv write to an
/// activation script. Flask's documentation, for one, says to set variables there.
fn activation_extended(dir: &Path) -> bool {
    [
        ("bin/activate", "hash -r"),
        ("Scripts/activate", "hash -r"),
        ("bin/activate.fish", "\nend"),
    ]
    .iter()
    .filter_map(|(script, last)| {
        let text = read_text(&dir.join(script), 64 * 1024)?;
        let mut added = text.rsplit_once(last)?.1.lines().skip(1);
        // Older scripts have the last command in a condition.
        Some(added.any(|line| !matches!(line.trim(), "" | "fi")))
    })
    .any(|extended| extended)
}

/// Conda's log of every change to an environment, which it needs to find one.
pub(super) const CONDA_HISTORY: &str = "conda-meta/history";

/// Variables that the user set for an environment with `conda env config vars set`,
/// which no reinstall brings back.
pub(super) const CONDA_STATE: &str = "conda-meta/state";

/// Claims every Conda environment for the same reason as [`virtualenv`], and offers one
/// beside Python code or an `environment.yml` that the list that `clean` saves restores as
/// it is. The `environment.yml` itself says less than that.
pub(super) fn conda(ctx: &Context<'_>) -> Option<Match> {
    let project = [
        "*.py",
        "*.ipynb",
        "pyproject.toml",
        "environment.yml",
        "environment.yaml",
    ];
    file(ctx.output, CONDA_HISTORY).then(|| {
        let restorable =
            any(ctx.parent, &project) && versions::conda_restores_all(ctx.output) == Some(true);
        Match::cache(versions::CONDA).protected_if(!restorable, Protection::Virtualenv)
    })
}

/// Parses the project's `pyproject.toml`, if it has a readable one.
fn pyproject(project: &Path) -> Option<toml::Table> {
    let text = read_text(&project.join("pyproject.toml"), 1024 * 1024)?;
    text.parse().ok()
}

/// Tests for dependencies listed in `pyproject.toml`: `[project]`'s own, or
/// Poetry's besides `python` itself.
///
/// A project that lists none says nothing about what its environment holds.
/// `dynamic = ["dependencies"]` only says that they are listed elsewhere.
fn declares_dependencies(project: &Path) -> bool {
    let Some(manifest) = pyproject(project) else {
        return false;
    };
    let standard = || manifest.get("project")?.get("dependencies")?.as_array();
    let poetry = || {
        let poetry = manifest.get("tool")?.get("poetry")?;
        poetry.get("dependencies")?.as_table()
    };
    standard().is_some_and(|list| !list.is_empty() && list.iter().all(toml::Value::is_str))
        || poetry().is_some_and(|table| table.keys().any(|name| name != "python"))
}

/// Top-level names that environment creators and installers write.
///
/// - `bin`, `Scripts`, `lib`, `Lib`, `include`, `Include`, `pyvenv.cfg` and
///   `.gitignore`: CPython `venv` (`EnvBuilder.ensure_directories`,
///   `create_git_ignore_file`), virtualenv and uv.
/// - `lib64`: the `lib` symlink that CPython `venv` (bpo-21197) and uv
///   (`uv-virtualenv/src/virtualenv.rs`) create on 64-bit POSIX other than macOS.
/// - `CACHEDIR.TAG`: virtualenv (`Creator.add_cachedir_tag`) and uv
///   (`cachedir::ensure_tag`).
/// - `.lock`: uv's environment lock (`PythonEnvironment::lock`).
/// - `.Python`: virtualenv's link to a macOS framework Python
///   (`CPython3macOsFramework`).
/// - `share`, `etc`: wheel data files, which the `venv` install scheme puts
///   under `data = {base}`, the environment root.
const VENV_ENTRIES: &[&str] = &[
    "bin",
    "Scripts",
    "lib",
    "Lib",
    "lib64",
    "include",
    "Include",
    "share",
    "etc",
    "pyvenv.cfg",
    ".gitignore",
    "CACHEDIR.TAG",
    ".lock",
    ".Python",
];

/// Tests that an environment holds nothing a creator or installer would not
/// put at its top level, such as a user's notes. nox sessions can have a `tmp`,
/// whose contents may be results.
fn only_venv_entries(dir: &Path) -> std::io::Result<bool> {
    for item in fs::read_dir(dir)? {
        let name = item?.file_name();
        let expected = VENV_ENTRIES.iter().any(|entry| name == *entry)
            || name == "tmp"
                && fs::read_dir(dir.join(name)).is_ok_and(|mut tmp| tmp.next().is_none());
        if !expected {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Matches a nonempty directory of nothing but regular CPython bytecode files.
///
/// Python ignores a file here whose source is gone, but it may be the last
/// copy of someone's code, so it keeps the directory.
fn bytecode(ctx: &Context<'_>) -> std::io::Result<Option<Match>> {
    let (mut found, mut orphan) = (false, false);
    for item in fs::read_dir(ctx.output)? {
        let item = item?;
        let name = item.file_name();
        let Some(module) = name.to_str().and_then(bytecode_module) else {
            return Ok(None);
        };
        if !item.file_type()?.is_file() {
            return Ok(None);
        }
        found = true;
        orphan |= !is_source(&ctx.parent.join(format!("{module}.py")))?;
    }
    Ok(found.then(|| {
        Match::build("rebuild this directory from its Python source files")
            .protected_if(orphan, Protection::MissingSource)
    }))
}

fn is_source(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata.is_file()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Returns the module that a CPython bytecode filename belongs to.
pub(super) fn bytecode_module(filename: &str) -> Option<&str> {
    let (module, cache_tag) = filename.strip_suffix(".pyc")?.rsplit_once(".cpython-")?;
    // pytest's assertion rewriter writes `<module>.<cache_tag>-pytest-<version>.pyc`
    // (`PYTEST_TAG` in `_pytest/assertion/rewrite.py`), never with `.opt-`.
    let (cache_tag, pytest) = match cache_tag.split_once("-pytest-") {
        Some((cache_tag, pytest)) => (cache_tag, Some(pytest)),
        None => (cache_tag, None),
    };
    let (version, opt) = cache_tag.split_once(".opt-").unwrap_or((cache_tag, "0"));
    (!module.is_empty()
        && digits(version)
        && digits(opt)
        && pytest.is_none_or(|pytest| opt == "0" && pytest_version(pytest)))
    .then_some(module)
}

/// Tests for a pytest version: dot-separated alphanumeric parts with a leading
/// release number, plus an optional `+local` part (`9.2.0`, `8.4.0rc1`,
/// `9.1.0.dev3+g1a2b3c4`).
fn pytest_version(text: &str) -> bool {
    let (public, local) = text.split_once('+').unwrap_or((text, "x"));
    let parts = |text: &str| {
        text.split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
    };
    public.split('.').next().is_some_and(digits) && parts(public) && parts(local)
}

/// Checks `dir/CACHEDIR.TAG` for the standard signature, without following symlinks.
pub(super) fn has_valid_tag(dir: &Path) -> std::io::Result<bool> {
    let mut file = match crate::fs::open_regular(&dir.join("CACHEDIR.TAG")) {
        Ok(file) => file,
        Err(_) => return Ok(false),
    };
    let mut prefix = [0; CACHEDIR_SIGNATURE.len()];
    match file.read_exact(&mut prefix) {
        Ok(()) => Ok(&prefix == CACHEDIR_SIGNATURE),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::{CACHEDIR_SIGNATURE, Protection, has_valid_tag};
    use crate::rules::{NestedProjectPolicy, recognize};
    use std::{fs, path::Path};
    use tempfile::tempdir;

    fn setup(name: &str) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let root = tempdir().unwrap();
        let parent = root.path().join("project");
        let output = parent.join(name);
        fs::create_dir_all(&output).unwrap();
        (root, parent, output)
    }

    fn assert_build(parent: &Path, output: &Path) {
        let found = recognize(output, parent).unwrap().unwrap();
        assert_eq!(found.rule.nested_projects, NestedProjectPolicy::Protect);
    }

    #[test]
    fn bytecode_requires_only_matching_source_backed_cpython_caches() {
        let (_root, parent, output) = setup("__pycache__");
        fs::write(parent.join("module.py"), "").unwrap();
        fs::write(output.join("module.cpython-311.pyc"), "").unwrap();
        fs::write(output.join("module.cpython-311.opt-1.pyc"), "").unwrap();
        assert_build(&parent, &output);

        fs::write(output.join("stray"), "").unwrap();
        assert!(recognize(&output, &parent).unwrap().is_none());
    }

    #[test]
    fn venv_requires_only_standard_top_level_entries() {
        let (_root, parent, output) = setup(".venv");
        fs::write(parent.join("requirements.txt"), "").unwrap();
        // The layout of `python3.14 -m venv`, plus uv's tag and lock.
        fs::create_dir_all(output.join("bin")).unwrap();
        fs::create_dir_all(output.join("include")).unwrap();
        fs::create_dir_all(output.join("lib/python3.14/site-packages")).unwrap();
        fs::write(output.join("bin/python"), "").unwrap();
        fs::write(output.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        fs::write(output.join(".gitignore"), "*\n").unwrap();
        fs::write(output.join("CACHEDIR.TAG"), CACHEDIR_SIGNATURE).unwrap();
        fs::write(output.join(".lock"), "").unwrap();
        let protection = || {
            recognize(&output, &parent)
                .unwrap()
                .unwrap()
                .rule
                .protection
        };
        let found = recognize(&output, &parent).unwrap().unwrap();
        assert_eq!(
            found.rule.nested_projects,
            NestedProjectPolicy::IncludeContents
        );
        assert_eq!(protection(), None);

        fs::write(output.join("notes.txt"), "keep me").unwrap();
        assert_eq!(protection(), Some(Protection::UnexpectedEntry));
        fs::remove_file(output.join("notes.txt")).unwrap();
        fs::create_dir(output.join("data")).unwrap();
        assert_eq!(protection(), Some(Protection::UnexpectedEntry));
        fs::remove_dir(output.join("data")).unwrap();

        // The ends of the scripts from Python 3.8 and 3.14, and with a variable added.
        for (script, text, added) in [
            ("activate", "if true ; then\n    hash -r\nfi\n", false),
            ("activate", "hash -r 2> /dev/null || true\n", false),
            ("activate", "hash -r 2> /dev/null\nexport KEY=1\n", true),
            ("activate.fish", "function a\n    b\nend\n", false),
            ("activate.fish", "if a\n    b\nend\n\nset -x KEY 1\n", true),
        ] {
            let script = output.join("bin").join(script);
            fs::write(&script, text).unwrap();
            let kept = added.then_some(Protection::SavedSettings);
            assert_eq!(protection(), kept, "{text}");
            fs::remove_file(script).unwrap();
        }
    }

    #[test]
    fn venv_accepts_a_pyproject_only_when_it_declares_dependencies() {
        let (_root, parent, output) = setup(".venv");
        fs::write(output.join("pyvenv.cfg"), "").unwrap();
        for (manifest, expected) in [
            ("[project]\ndependencies = ['idna']", true),
            (
                "[tool.poetry.dependencies]\npython = '^3.12'\nidna = '*'",
                true,
            ),
            ("[project]\ndynamic = ['dependencies']", false),
            ("[project]\ndependencies = []", false),
            ("[project]\ndependencies = [42]", false),
            ("[tool.poetry.dependencies]\npython = '^3.12'", false),
            ("[tool.ruff]\nline-length = 100", false),
            ("[project]\ndependencies = ['idna'", false),
        ] {
            fs::write(parent.join("pyproject.toml"), manifest).unwrap();
            let found = recognize(&output, &parent).unwrap().unwrap();
            let protection = (!expected).then_some(Protection::Virtualenv);
            assert_eq!(found.rule.protection, protection, "{manifest}");
        }
    }

    #[test]
    fn bytecode_accepts_pytest_rewrites_but_not_near_misses() {
        let (_root, parent, output) = setup("__pycache__");
        fs::write(parent.join("test_x.py"), "").unwrap();
        let pyc = output.join("test_x.cpython-314-pytest-9.2.0.pyc");
        fs::write(&pyc, "").unwrap();
        fs::write(output.join("test_x.cpython-314.pyc"), "").unwrap();
        assert_build(&parent, &output);
        fs::remove_file(&pyc).unwrap();
        for near_miss in [
            "test_x.cpython-314-pytest-.pyc",
            "test_x.cpython-314-pytest-9..0.pyc",
            "test_x.cpython-314-pytest-v9.2.0.pyc",
            "test_x.cpython-314-pytest-9.2.0-x.pyc",
            "test_x.cpython-314-pytest-9.2.0.opt-1.pyc",
            "test_x.cpython-314.opt-1-pytest-9.2.0.pyc",
            "test_x.cpython-314-pytes-9.2.0.pyc",
            "test_x.cpython-3a-pytest-9.2.0.pyc",
        ] {
            let path = output.join(near_miss);
            fs::write(&path, "").unwrap();
            assert!(
                recognize(&output, &parent).unwrap().is_none(),
                "{near_miss}"
            );
            fs::remove_file(path).unwrap();
        }
        for accepted in [
            "test_x.cpython-314-pytest-8.4.0rc1.pyc",
            "test_x.cpython-314-pytest-9.1.0.dev3+g1a2b3c4.pyc",
        ] {
            let path = output.join(accepted);
            fs::write(&path, "").unwrap();
            assert_build(&parent, &output);
            fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn bytecode_rejects_orphans_directories_and_symlinks() {
        let (_root, parent, output) = setup("__pycache__");
        let protection = || {
            let found = recognize(&output, &parent).unwrap().unwrap();
            found.rule.protection
        };
        fs::write(parent.join("module.py"), "").unwrap();
        fs::write(output.join("module.cpython-311.pyc"), "").unwrap();
        fs::write(output.join("orphan.cpython-311.pyc"), "").unwrap();
        assert_eq!(protection(), Some(Protection::MissingSource));
        fs::write(parent.join("orphan.py"), "").unwrap();
        assert_eq!(protection(), None);
        fs::create_dir(output.join("nested")).unwrap();
        assert!(recognize(&output, &parent).unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn bytecode_rejects_symlink_entries_and_sources() {
        use std::os::unix::fs::symlink;
        let (_root, parent, output) = setup("__pycache__");
        fs::write(parent.join("module.py"), "").unwrap();
        symlink(
            parent.join("module.py"),
            output.join("module.cpython-311.pyc"),
        )
        .unwrap();
        assert!(recognize(&output, &parent).unwrap().is_none());
        fs::remove_file(output.join("module.cpython-311.pyc")).unwrap();
        fs::write(output.join("module.cpython-311.pyc"), "").unwrap();
        fs::remove_file(parent.join("module.py")).unwrap();
        symlink(
            output.join("module.cpython-311.pyc"),
            parent.join("module.py"),
        )
        .unwrap();
        let found = recognize(&output, &parent).unwrap().unwrap();
        assert_eq!(found.rule.protection, Some(Protection::MissingSource));
    }

    #[test]
    fn cache_tag_prefix_is_bounded_and_requires_regular_file() {
        let (_root, _parent, output) = setup("cache");
        let tag = output.join("CACHEDIR.TAG");
        fs::write(
            &tag,
            [CACHEDIR_SIGNATURE.as_slice(), &[0; 1024 * 1024]].concat(),
        )
        .unwrap();
        assert!(has_valid_tag(&output).unwrap());
        fs::write(&tag, b"short").unwrap();
        assert!(!has_valid_tag(&output).unwrap());
        fs::remove_file(&tag).unwrap();
        fs::create_dir(&tag).unwrap();
        assert!(!has_valid_tag(&output).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn cache_tag_rejects_symlink() {
        use std::os::unix::fs::symlink;
        let (_root, _parent, output) = setup("cache");
        let external = output.with_extension("tag");
        fs::write(&external, CACHEDIR_SIGNATURE).unwrap();
        symlink(external, output.join("CACHEDIR.TAG")).unwrap();
        assert!(!has_valid_tag(&output).unwrap());
    }
}
