//! What an output that `clean` deletes was made with: the exact versions in a
//! virtualenv, Conda environment or npm install, which nothing else may record, and the
//! compiler.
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
    if hint == CONDA {
        let conda = Conda::read(output).ok_or("cannot read Conda's records")?;
        return Ok((None, Some(("yml", conda.list(output)?.into_bytes()))));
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
                let python = python?;
                // Conda links `python3.1` to `python3.12`.
                if python.file_type()?.is_dir() {
                    sites.push(python.path().join("site-packages"));
                }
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
    let python = made_with?;
    let minor = python.strip_prefix("Python 3.")?.split('.').next()?;
    if packages.peek().is_none() || !on_index(packages, minor.parse().ok()) {
        return Some(false);
    }
    let recorded = recorded_files(venv, &HashSet::new())?;
    only_recorded(venv, &recorded, |dir, name| {
        dir == venv
            || ["bin", "Scripts"].iter().any(|bin| dir == venv.join(bin)) && is_venv_script(name)
    })
}

/// Whether all that these `lines` name is on the usual index. Local versions such as
/// `2.1.0+cu118` are not. `pip` records since 20.1, which is older than Python 3.9, if a
/// package came from elsewhere.
fn on_index<'a>(mut lines: impl Iterator<Item = &'a str>, python_minor: Option<u32>) -> bool {
    python_minor.is_some_and(|minor| minor >= 9)
        && lines.all(|line| !line.contains(['#', '@', '+']))
}

/// Whether each file below `root` is in `recorded`, was `made` with the environment, or is
/// the bytecode of a recorded one.
fn only_recorded(
    root: &Path,
    recorded: &HashSet<PathBuf>,
    made: impl Fn(&Path, &str) -> bool,
) -> Option<bool> {
    let mut rest = vec![root.to_owned()];
    while let Some(dir) = rest.pop() {
        for entry in fs::read_dir(&dir).ok()? {
            let entry = entry.ok()?;
            let (path, name) = (entry.path(), entry.file_name());
            let name = name.to_str()?;
            let compiled = || {
                let module = super::python::bytecode_module(name)?;
                let source = dir.parent()?.join(format!("{module}.py"));
                Some(dir.ends_with("__pycache__") && recorded.contains(&source))
            };
            if entry.file_type().ok()?.is_dir() {
                rest.push(path);
            } else if !recorded.contains(&path) && !made(&dir, name) && compiled() != Some(true) {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// What Conda recorded in an environment, a JSON file for each package.
struct Conda {
    /// Such as `https://conda.anaconda.org/conda-forge::numpy=2.5.5=py312hfb93532_1`.
    packages: BTreeSet<String>,
    /// Every file of a package, and the records themselves.
    files: HashSet<PathBuf>,
    /// The minor version of Python 3.
    python: Option<u32>,
}

/// The hint of a Conda environment whose list `clean` saves.
pub(crate) const CONDA: &str = "recreate the Conda environment with the versions that clean saves";

/// Channels that anyone can read and that keep what they published. The owner of any other
/// on `conda.anaconda.org` may delete a package or make it private.
const CHANNELS: [&str; 7] = [
    "https://conda.anaconda.org/bioconda",
    "https://conda.anaconda.org/conda-forge",
    "https://conda.anaconda.org/nvidia",
    "https://conda.anaconda.org/pytorch",
    "https://repo.anaconda.com/pkgs/main",
    "https://repo.anaconda.com/pkgs/msys2",
    "https://repo.anaconda.com/pkgs/r",
];

impl Conda {
    /// `None` if a record cannot be read, or a package is not from [`CHANNELS`].
    fn read(env: &Path) -> Option<Self> {
        let meta = env.join("conda-meta");
        // The time of creation is there since Conda 25.
        let mut conda = Self {
            packages: BTreeSet::new(),
            files: ["history", "created_at"].map(|name| meta.join(name)).into(),
            python: None,
        };
        for entry in fs::read_dir(&meta).ok()? {
            let path = entry.ok()?.path();
            if path.extension().is_none_or(|kind| kind != "json") {
                continue;
            }
            let record = read_json(&path, 64 * 1024 * 1024)?;
            // `_openmp_mutex` begins with a character that none of the others may.
            let field = |key: &str, others| {
                let text = record[key].as_str()?;
                plain(text.trim_start_matches('_'), others).then_some(text)
            };
            let (name, version) = (field("name", "._-")?, field("version", "._+!")?);
            // `<channel>/<platform>/<file>`
            let channel = field("url", "-._~:/+!")?.rsplitn(3, '/').nth(2)?;
            if !CHANNELS.contains(&channel) {
                return None;
            }
            if name == "python" {
                let minor = version.strip_prefix("3.")?.split('.').next()?;
                conda.python = minor.parse().ok();
            }
            let build = field("build", "._")?;
            conda
                .packages
                .insert(format!("{channel}::{name}={version}={build}"));
            for file in record["files"].as_array()? {
                conda.files.insert(env.join(file.as_str()?));
            }
            conda.files.insert(path);
        }
        (!conda.packages.is_empty()).then_some(conda)
    }

    /// The lines for what `pip` or uv installed.
    fn pip(&self, env: &Path) -> Result<BTreeSet<String>> {
        let mut lines = BTreeSet::new();
        for site in site_packages(env)? {
            for entry in fs::read_dir(site)? {
                let path = entry?.path();
                let metadata = ["", "METADATA", "PKG-INFO"].map(|name| path.join(name));
                if !metadata.iter().any(|file| self.files.contains(file)) {
                    lines.extend(requirement(&path)?);
                }
            }
        }
        Ok(lines)
    }

    /// An `environment.yml`.
    fn list(&self, env: &Path) -> Result<String> {
        let channels: BTreeSet<_> = self
            .packages
            .iter()
            .filter_map(|package| package.split_once("::"))
            .map(|(channel, _)| channel)
            .collect();
        let mut list = format!("# Conda on {}\nchannels:\n", std::env::consts::OS);
        for channel in channels {
            list.push_str(&format!("  - {channel}\n"));
        }
        list.push_str("dependencies:\n");
        for package in &self.packages {
            list.push_str(&format!("  - {package}\n"));
        }
        let pip = self.pip(env)?;
        if !pip.is_empty() {
            list.push_str("  - pip:\n");
        }
        for line in pip {
            list.push_str(&format!("    - {line}\n"));
        }
        Ok(list)
    }
}

/// [`restores_all`] for a Conda environment. Variables that the user set, scripts that run
/// on activation and pinned versions are in files that no package recorded.
pub(crate) fn conda_restores_all(env: &Path) -> Option<bool> {
    let conda = Conda::read(env)?;
    let pip = conda.pip(env).ok()?;
    if !pip.is_empty() && !on_index(pip.iter().map(String::as_str), conda.python) {
        return Some(false);
    }
    let mut recorded = recorded_files(env, &conda.files)?;
    recorded.extend(conda.files);
    only_recorded(env, &recorded, |_, _| false)
}

/// Every file that `pip` or uv recorded for a package in `venv`, and those of virtualenv
/// beside them. `None` if anything else installed one, unless it is in `others`, or a
/// record cannot be read.
fn recorded_files(venv: &Path, others: &HashSet<PathBuf>) -> Option<HashSet<PathBuf>> {
    let mut recorded = HashSet::new();
    for site in site_packages(venv).ok()? {
        recorded.extend(["_virtualenv.py", "_virtualenv.pth"].map(|name| site.join(name)));
        for entry in fs::read_dir(&site).ok()? {
            let info = entry.ok()?.path();
            if info.extension().is_none_or(|kind| kind != "dist-info")
                || others.contains(&info.join("METADATA"))
            {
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
