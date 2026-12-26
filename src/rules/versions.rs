//! What an output that `clean` deletes was made with: the exact versions in a
//! virtualenv or npm install, which nothing else may record, and the compiler.
//!
//! All of it is untrusted text. In a list, whatever is not plainly a version or a
//! web address becomes a comment, with quotes and escapes, so nothing in it can
//! start a second line or an option, or name a variable for `pip` to fill in.

use super::{digits, directory, file, javascript::install, read_json, read_text};
use crate::{
    Result,
    fs::{present, read_regular},
};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::{Component, Path, PathBuf},
};

/// What an output was made with, such as `Python 3.11.4` or `rustc 1.97.1`, and
/// the extension and contents of a file that lists the versions installed in it.
pub(crate) type Origin = (Option<String>, Option<(&'static str, Vec<u8>)>);

/// Read the origin of `output`, whose rule gave `hint`.
///
/// # Errors
/// The versions installed in it cannot be read, so it must stay.
pub(crate) fn origin(output: &Path, hint: &str) -> Result<Origin> {
    if file(output, "pyvenv.cfg") {
        return virtualenv(output);
    }
    if hint == install::UNLOCKED {
        let lock = read_regular(&output.join(install::HIDDEN_LOCK), install::STATE_LIMIT);
        let lock = lock.ok_or("cannot read npm's list of packages")?;
        return Ok((None, Some(("json", lock))));
    }
    Ok((rustc(output), None))
}

/// Whether `text` is as short and plain as `Python 3.11.4` or `rustc 1.97.1-nightly`.
pub(crate) fn is_made_with(text: &str) -> bool {
    text.split_once(' ').is_some_and(|(tool, version)| {
        let (numbers, channel) = version.split_once('-').unwrap_or((version, "stable"));
        matches!(tool, "Python" | "rustc")
            && version.len() < 24
            && numbers.contains('.')
            && numbers.split('.').all(digits)
            && plain(channel, ".")
    })
}

/// Tests for nonempty ASCII letters, digits and characters in `others`, not
/// starting with one of those.
pub(crate) fn plain(text: &str, others: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || others.contains(c))
}

/// Cargo keeps the answer to `rustc -vV`, which begins with the version.
fn rustc(output: &Path) -> Option<String> {
    let info = read_json(&output.join(".rustc_info.json"), 1024 * 1024)?;
    let mut answers = info["outputs"].as_object()?.values();
    let version = answers.find_map(|answer| answer["stdout"].as_str()?.strip_prefix("rustc "))?;
    let made_with = format!("rustc {}", version.split_whitespace().next()?);
    is_made_with(&made_with).then_some(made_with)
}

/// List a virtualenv as a requirements file.
fn virtualenv(venv: &Path) -> Result<Origin> {
    let config = read_text(&venv.join("pyvenv.cfg"), 64 * 1024).unwrap_or_default();
    let value = |key| {
        let mut settings = config.lines().filter_map(|line| line.split_once('='));
        settings.find_map(|(name, value)| (name.trim() == key).then_some(value.trim()))
    };
    // `3.11.4`, or `3.11.4.final.0` from virtualenv.
    let version = value("version").or_else(|| value("version_info"));
    let numbers = version.unwrap_or_default().split('.');
    let numbers: Vec<_> = numbers.take_while(|part| digits(part)).take(3).collect();
    let made_with = Some(format!("Python {}", numbers.join("."))).filter(|text| is_made_with(text));

    let mut lines = BTreeSet::new();
    for site in site_packages(venv)? {
        for entry in fs::read_dir(site)? {
            lines.extend(requirement(&entry?.path())?);
        }
    }
    let python = made_with.as_deref().unwrap_or("Python");
    let mut list = format!("# {python} on {}\n", std::env::consts::OS);
    if value("include-system-site-packages") == Some("true") {
        list.push_str("# It also saw the packages of the system, which are not listed.\n");
    }
    for line in lines {
        list.push_str(&line);
        list.push('\n');
    }
    Ok((made_with, Some(("txt", list.into_bytes()))))
}

fn site_packages(venv: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut sites = vec![venv.join("Lib/site-packages")];
    for lib in ["lib", "lib64"] {
        if directory(venv, lib) {
            for python in fs::read_dir(venv.join(lib))? {
                sites.push(python?.path().join("site-packages"));
            }
        }
    }
    sites.retain(|site| site.is_dir());
    Ok(sites)
}

/// Whether the list of [`virtualenv`] restores all of `venv`: every package comes from
/// an index, and `pip` or uv recorded every file, apart from those that `venv`,
/// virtualenv and uv create and the bytecode of recorded files. The top level is up to
/// the caller.
pub(crate) fn restores_all(venv: &Path) -> Option<bool> {
    let (made_with, list) = virtualenv(venv).ok()?;
    let list = String::from_utf8(list?.1).ok()?;
    let mut packages = list.lines().skip(1).peekable();
    // `pip` records since 20.1, which is older than Python 3.9, if a package came from
    // elsewhere. Local versions such as `2.1.0+cu118` are not on the usual index.
    let minor = made_with?
        .strip_prefix("Python 3.")?
        .split('.')
        .next()?
        .parse();
    if !minor.is_ok_and(|minor: u32| minor >= 9)
        || packages.peek().is_none()
        || !packages.all(|line| !line.contains(['#', '@', '+']))
    {
        return Some(false);
    }
    let recorded = recorded_files(venv)?;
    let mut rest = vec![venv.to_owned()];
    while let Some(dir) = rest.pop() {
        for entry in fs::read_dir(&dir).ok()? {
            let entry = entry.ok()?;
            let (path, name) = (entry.path(), entry.file_name());
            let name = name.to_str()?;
            let made = || match dir.strip_prefix(venv).ok()?.to_str()? {
                "" => Some(true),
                "bin" | "Scripts" => Some(is_venv_script(name)),
                _ => {
                    let module = super::python::bytecode_module(name)?;
                    let source = dir.parent()?.join(format!("{module}.py"));
                    Some(dir.ends_with("__pycache__") && recorded.contains(&source))
                }
            };
            if entry.file_type().ok()?.is_dir() {
                rest.push(path);
            } else if !recorded.contains(&path) && made() != Some(true) {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Every file that `pip` or uv recorded for a package in `venv`, and those of virtualenv
/// beside them. `None` if anything else installed one, or a record cannot be read.
fn recorded_files(venv: &Path) -> Option<HashSet<PathBuf>> {
    let mut recorded = HashSet::new();
    for site in site_packages(venv).ok()? {
        recorded.extend(["_virtualenv.py", "_virtualenv.pth"].map(|name| site.join(name)));
        for entry in fs::read_dir(&site).ok()? {
            let info = entry.ok()?.path();
            if info.extension().is_none_or(|kind| kind != "dist-info") {
                continue;
            }
            let installer = read_text(&info.join("INSTALLER"), 1024)?;
            if !matches!(installer.trim(), "pip" | "uv") {
                return None;
            }
            // `PATH,HASH,SIZE`, with quotes around a path that has a comma.
            for line in read_text(&info.join("RECORD"), 32 * 1024 * 1024)?.lines() {
                let mut file = site.clone();
                let path = line.rsplitn(3, ',').nth(2)?.trim_matches('"');
                for part in Path::new(path).components() {
                    match part {
                        Component::ParentDir => _ = file.pop(),
                        part => file.push(part),
                    }
                }
                recorded.insert(file);
            }
        }
    }
    Some(recorded)
}

/// Whether `venv`, virtualenv or uv writes `name` beside the commands of the packages.
fn is_venv_script(name: &str) -> bool {
    let interpreter = name
        .strip_prefix("python")
        .map(|rest| rest.strip_suffix(".exe").unwrap_or(rest));
    let version = |rest: &str| {
        rest.bytes()
            .all(|b| b.is_ascii_digit() || b".tw".contains(&b))
    };
    let script = name.to_ascii_lowercase();
    let shell = script
        .strip_prefix("activate")
        .or_else(|| script.strip_prefix("deactivate"));
    interpreter.is_some_and(version)
        || shell.is_some_and(|kind| {
            let kinds = [
                "", ".bat", ".csh", ".fish", ".nu", ".ps1", ".xsh", "_this.py",
            ];
            kinds.contains(&kind)
        })
        || matches!(name, "pydoc.bat" | "𝜋thon")
}

/// The line for one entry of `site-packages`, or `None` if it records no package.
/// What `pip` cannot fetch again, such as an editable project, becomes a comment.
fn requirement(path: &Path) -> Result<Option<String>> {
    let entry = path.file_name().unwrap_or_default().to_string_lossy();
    let (stem, kind) = entry.rsplit_once('.').unwrap_or_default();
    // An egg ends in the Python it was built for: `idna-3.4-py3.11.egg-info`.
    let stem = match kind {
        "dist-info" => stem,
        "egg-info" | "egg" => match stem.rsplit_once("-py") {
            Some((stem, python)) if python.starts_with(|c: char| c.is_ascii_digit()) => stem,
            _ => stem,
        },
        "egg-link" => return Ok(Some(format!("# not pinned: {stem:?}, editable"))),
        _ => return Ok(None),
    };
    let direct = path.join("direct_url.json");
    // An old `.egg-info` can be a file.
    let from_index = path.is_file() || !present(&direct)?;
    let direct = read_json(&direct, 64 * 1024).unwrap_or_default();
    let url = direct["url"].as_str();
    let pinned = || {
        let (name, version) = stem.rsplit_once('-')?;
        if !plain(name, "._-")
            || !version.starts_with(|c: char| c.is_ascii_digit())
            || !plain(version, "._+!")
        {
            return None;
        }
        if from_index {
            return Some(format!("{name}=={version}"));
        }
        let url = url?;
        let web = ["https://", "http://", "ssh://", "git://"];
        if !web.iter().any(|scheme| url.starts_with(scheme)) || !plain(url, "-._~:/?&=%+@") {
            return None;
        }
        let field = |value: &serde_json::Value, others| {
            value
                .as_str()
                .filter(|text| plain(text, others))
                .map(str::to_owned)
        };
        let dir = match &direct["subdirectory"] {
            serde_json::Value::Null => String::new(),
            dir => format!("#subdirectory={}", field(dir, "._-/")?),
        };
        let vcs = &direct["vcs_info"];
        if vcs.is_null() {
            return Some(format!("{name} @ {url}{dir}"));
        }
        let (tool, commit) = (field(&vcs["vcs"], "")?, field(&vcs["commit_id"], "")?);
        Some(format!("{name} @ {tool}+{url}@{commit}{dir}"))
    };
    Ok(pinned().or_else(|| {
        let from = url.map(|url| format!(" from {url:?}")).unwrap_or_default();
        Some(format!("# not pinned: {stem:?}{from}"))
    }))
}
