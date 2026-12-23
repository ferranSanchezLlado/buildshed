//! What an output that `clean` deletes was made with: the exact versions in a
//! virtualenv or npm install, which nothing else may record, and the compiler.
//!
//! All of it is untrusted text. In a list, whatever is not plainly a version or a
//! web address becomes a comment, with quotes and escapes, so nothing in it can
//! start a second line or an option, or name a variable for `pip` to fill in.

use super::{digits, directory, file, javascript::node, read_json, read_text};
use crate::{
    Result,
    fs::{present, read_regular},
};
use std::{collections::BTreeSet, fs, path::Path};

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
    if hint == node::UNLOCKED {
        let lock = read_regular(&output.join(node::HIDDEN_LOCK), node::STATE_LIMIT);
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
    let mut sites = vec![venv.join("Lib/site-packages")];
    for lib in ["lib", "lib64"] {
        if directory(venv, lib) {
            for python in fs::read_dir(venv.join(lib))? {
                sites.push(python?.path().join("site-packages"));
            }
        }
    }
    for site in sites.iter().filter(|site| site.is_dir()) {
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
