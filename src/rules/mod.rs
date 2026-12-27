//! Tool-specific output signatures. A match only nominates a candidate;
//! [`crate::scan::removal`] still applies every protection check.
//!
//! [`recognize`] walks the [`RULES`] of [`registry`] in order and stops at the
//! first answer:
//!
//! ```text
//! output ──▶ RULES[0] ──▶ RULES[1] ──▶ … ──▶ None
//!               │
//!               ├─ Entry, Check, Holding, Fallible: a match ▶ that match
//!               ├─ Fallible: an I/O error ───────────────▶ the error
//!               └─ Terminal: its markers claim the output ▶ the recognizer's
//!                                                          answer, even None
//! ```
//!
//! Register each rule there under its tool name, which `--only` then accepts
//! and the documentation must list, and each project marker in [`PROJECT_MANIFESTS`].
//! What a tool writes into its output like a project goes into [`inside`], and a cache
//! that comes back by itself into [`AUTOMATIC`].
//! Use [`Match::build`] when a nested project must survive, or [`Match::cache`]
//! when manifests are expected contents (such as installed dependencies).
//!
//! Recognizers are grouped by ecosystem in [`javascript`], [`python`],
//! [`native`] and [`platform`]; single-ecosystem modules stay at this level,
//! and [`table`] holds the declarative [`Rule::Entry`] signatures.

use crate::{
    fs::{holds_only, list::Entry, read_regular},
    protection::Protection,
};
use std::{
    ffi::OsStr,
    path::{Component, Path},
    sync::{Arc, Mutex},
};

mod beam;
mod bundler;
mod cargo;
mod cocoapods;
mod composer;
mod dart;
mod esp_idf;
pub(crate) mod file;
mod go;
mod godot;
pub(crate) mod inside;
mod javascript;
mod julia;
mod jvm;
mod lean;
pub(crate) mod native;
mod pixi;
mod platform;
mod purescript;
mod python;
mod registry;
pub(crate) mod review;
mod solidity;
mod sphinx;
mod table;
mod terraform;
mod toolchains;
mod unity;
pub(crate) mod versions;

#[cfg(test)]
mod tests;

use registry::{PROJECT_MANIFESTS, RULES};

/// A candidate output and the active scan root, as seen by every recognizer.
struct Context<'a> {
    /// `output.parent()`, which most signatures inspect.
    parent: &'a Path,
    output: &'a Path,
    /// The output's file name, lossily decoded.
    name: &'a str,
    scope: &'a Path,
}

impl<'a> Context<'a> {
    /// The project that `names`, which lead from it to the output's parent
    /// (see [`layout`]), place in scope.
    fn project(&self, names: &[&str]) -> Option<&'a Path> {
        layout(self.parent, names).filter(|project| project.starts_with(self.scope))
    }
}

/// The tool name of linked Git worktrees.
pub(crate) const WORKTREE: &str = "worktree";

/// Caches that their tool makes again when it next runs, so that nobody has to.
pub(crate) const AUTOMATIC: &[&str] = &[
    "__pycache__",
    ".mypy_cache",
    ".parcel-cache",
    ".pytest_cache",
    ".ruff_cache",
    ".vite",
    "bootsnap",
];

/// Every `--only` name, sorted: those of [`RULES`], [`file::TOOLS`] and [`WORKTREE`].
pub(crate) fn tools() -> Vec<&'static str> {
    let rules = RULES.iter().map(|(tool, _)| *tool);
    let mut tools: Vec<_> = rules.chain(file::TOOLS).chain([WORKTREE]).collect();
    tools.sort_unstable();
    tools.dedup();
    tools
}

/// The tools whose outputs may become candidates (`--only`).
#[derive(Debug, Default)]
pub(crate) enum ToolFilter {
    #[default]
    All,
    Outputs,
    Only(Vec<String>),
}

impl ToolFilter {
    /// Select `names`, already validated against [`tools`] by the CLI; an empty list selects every tool.
    pub(crate) fn new(names: &[String]) -> Self {
        if names.is_empty() {
            Self::All
        } else {
            Self::Only(names.to_vec())
        }
    }

    pub(crate) fn selects(&self, tool: &str) -> bool {
        match self {
            Self::All => true,
            Self::Outputs => tool != WORKTREE,
            Self::Only(tools) => tools.iter().any(|name| name == tool),
        }
    }
}

/// A recognized output and the tool whose rule claimed it.
#[derive(Debug, PartialEq)]
pub(crate) struct Recognized {
    pub(crate) tool: &'static str,
    pub(crate) rule: Match,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Match {
    /// Short command or action that can recreate the matched output.
    pub(crate) hint: &'static str,
    pub(crate) nested_projects: NestedProjectPolicy,
    /// A reason found by the recognizer itself to keep the claimed output.
    pub(crate) protection: Option<Protection>,
    /// Its evidence lies in another output, so it must be deleted first.
    pub(crate) first: bool,
}

/// How removal treats project manifests found inside a matched output.
#[derive(Debug, PartialEq)]
pub(crate) enum NestedProjectPolicy {
    /// A nested manifest protects the entire enclosing output from removal.
    Protect,
    /// Nested manifests are expected cache contents.
    IncludeContents,
}

impl Match {
    /// Build output can be recreated, but nested projects remain protected.
    pub(crate) fn build(hint: &'static str) -> Self {
        Self {
            hint,
            nested_projects: NestedProjectPolicy::Protect,
            protection: None,
            first: false,
        }
    }

    /// Dependency or cache contents may include manifests of installed packages.
    pub(crate) fn cache(hint: &'static str) -> Self {
        Self {
            nested_projects: NestedProjectPolicy::IncludeContents,
            ..Self::build(hint)
        }
    }

    /// Delete the output before any that is not `first` and may hold its evidence.
    pub(crate) fn first(self) -> Self {
        Self {
            first: true,
            ..self
        }
    }

    /// Claim the output for its tool but keep it, for `reason`; its contents
    /// are not cleaned either.
    pub(crate) fn protected(self, reason: Protection) -> Self {
        Self {
            protection: Some(reason),
            ..self
        }
    }

    /// [`Self::protected`] if `keep` holds, else unchanged.
    pub(crate) fn protected_if(self, keep: bool, reason: Protection) -> Self {
        if keep { self.protected(reason) } else { self }
    }
}

type Recognizer = for<'a> fn(&Context<'a>) -> Option<Match>;

enum Rule {
    /// A match ends dispatch.
    Check(Recognizer),
    /// A match or an I/O error ends dispatch.
    Fallible(for<'a> fn(&Context<'a>) -> crate::Result<Option<Match>>),
    /// A [`Rule::Check`] for outputs of any name that hold one of these entries.
    Holding(&'static [&'static str], Recognizer),
    /// Once the marker test claims a candidate, even a no-match ends dispatch.
    /// The test can only succeed if the output holds one of the entries.
    Terminal(&'static [&'static str], fn(&Path) -> bool, Recognizer),
    /// A fixed signature; a match ends dispatch.
    Entry(table::Entry),
}

impl Rule {
    const fn build(
        output: &'static str,
        manifests: &'static [&'static str],
        markers: &'static [&'static str],
        hint: &'static str,
    ) -> Self {
        Self::Entry(table::Entry {
            output,
            manifests,
            markers,
            hint,
            kind: Match::build,
        })
    }

    const fn cache(
        output: &'static str,
        manifests: &'static [&'static str],
        markers: &'static [&'static str],
        hint: &'static str,
    ) -> Self {
        Self::Entry(table::Entry {
            output,
            manifests,
            markers,
            hint,
            kind: Match::cache,
        })
    }
}

/// Returns the first rule's answer for `output`, judging project ancestry only
/// at or below `scope`, the active scan root.
pub(crate) fn recognize(output: &Path, scope: &Path) -> crate::Result<Option<Recognized>> {
    let found = recognize_listed(output, scope, None);
    // Every fixture also checks that a rule's entry names agree with its recognizer.
    #[cfg(test)]
    if let (Ok(found), Ok(entries)) = (&found, crate::fs::list::list(output)) {
        let listed = recognize_listed(output, scope, Some(&entries)).unwrap();
        assert_eq!(found, &listed, "{output:?}");
    }
    found
}

/// [`recognize`] for an output already listed as `entries`, whose names rule
/// out most rules without a lookup. Cleanup never relies on such a listing.
pub(crate) fn recognize_listed(
    output: &Path,
    scope: &Path,
    entries: Option<&[Entry]>,
) -> crate::Result<Option<Recognized>> {
    let (Some(parent), Some(name)) = (output.parent(), output.file_name()) else {
        return Ok(None);
    };
    let name = name.to_string_lossy();
    let ctx = Context {
        parent,
        output,
        name: &name,
        scope,
    };
    // As in `holds_git_data`, only the filesystem knows how names compare.
    let holds = |names: &[&str]| {
        entries.is_none_or(|entries| {
            entries.iter().any(|entry| {
                names
                    .iter()
                    .any(|name| entry.name.eq_ignore_ascii_case(name))
            })
        })
    };
    for &(tool, ref rule) in RULES {
        let found = match rule {
            Rule::Check(recognize) => recognize(&ctx),
            Rule::Holding(names, recognize) if holds(names) => recognize(&ctx),
            Rule::Fallible(recognize) => recognize(&ctx)?,
            Rule::Terminal(names, claims, recognize) if holds(names) && claims(output) => {
                return Ok(recognize(&ctx).map(|rule| Recognized { tool, rule }));
            }
            Rule::Holding(..) | Rule::Terminal(..) => None,
            Rule::Entry(entry) => entry.recognize(&ctx),
        };
        if let Some(rule) = found {
            return Ok(Some(Recognized { tool, rule }));
        }
    }
    Ok(None)
}

/// Whether `dir` is an installed package: anything in a `node_modules` but the
/// caches of the project's own tools. What looks like a build output inside is
/// what the package shipped, or what installing it built.
pub(crate) fn installed_package(dir: &Path) -> bool {
    layout(dir, &["node_modules", "*"]).is_some()
        && !matches!(
            dir.file_name().and_then(OsStr::to_str),
            Some(".cache" | ".vite")
        )
}

/// Whether `dir` is a virtualenv, a Conda environment or a Go module cache.
pub(crate) fn environment(dir: &Path) -> bool {
    file(dir, "pyvenv.cfg") || file(dir, python::CONDA_HISTORY) || go::is_module_cache(dir)
}

/// Reports whether a filename marks a project, including those named after it.
pub(crate) fn is_project_manifest(name: &OsStr) -> bool {
    PROJECT_MANIFESTS.iter().any(|manifest| name == *manifest)
        || microsoft_project(name)
        || [".cabal", ".uproject", ".xpr"]
            .iter()
            .any(|ext| ends_with_ci(name, ext))
}

fn microsoft_project(name: &OsStr) -> bool {
    [".csproj", ".fsproj", ".vbproj", ".vcxproj"]
        .iter()
        .any(|ext| ends_with_ci(name, ext))
}

/// A part of a file name, or nothing if there is none or it is not UTF-8.
fn text(part: Option<&OsStr>) -> &str {
    part.and_then(OsStr::to_str).unwrap_or_default()
}

/// Tests for an ASCII case-insensitive filename suffix.
fn ends_with_ci(name: &OsStr, suffix: &str) -> bool {
    let (name, suffix) = (name.as_encoded_bytes(), suffix.as_bytes());
    name.len() >= suffix.len() && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// Tests for exactly `len` ASCII hex digits of either case.
fn hex(name: &[u8], len: usize) -> bool {
    name.len() == len && name.iter().all(u8::is_ascii_hexdigit)
}

/// Tests for exactly `len` lowercase ASCII hex digits.
fn lower_hex(name: &[u8], len: usize) -> bool {
    name.len() == len && name.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Tests for a nonempty run of ASCII decimal digits.
fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// Tests for a nonempty relative path of ordinary names: no root, `.` or `..`.
fn plain_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

/// `path` as tools write it: on Windows, scanned paths are verbatim (`\\?\C:\…`).
pub(crate) fn plain(path: &Path) -> &Path {
    path.to_str()
        .filter(|_| cfg!(windows))
        .and_then(|path| path.strip_prefix(r"\\?\"))
        // The rest of a network path, `\\?\UNC\…`, is not one.
        .filter(|path| !path.starts_with(r"UNC\"))
        .map_or(path, Path::new)
}

/// Whether a tool downloads `url` from elsewhere, not from a local path, whose
/// copy here may be the last.
fn remote(url: &str) -> bool {
    let local = url
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"));
    url.contains("://") && !local || url.starts_with("git@")
}

/// Yields `start` and its ancestors while they remain within `scope`, inclusive.
fn ancestors_in_scope<'a>(start: &'a Path, scope: &Path) -> impl Iterator<Item = &'a Path> {
    start
        .ancestors()
        .take_while(move |path| path.starts_with(scope))
}

/// Whether `dir` is the user's home. Scan paths are canonical, so a home
/// reached through a symlink is resolved too.
fn is_home(dir: &Path) -> bool {
    std::env::home_dir()
        .is_some_and(|home| dir == home || home.canonicalize().is_ok_and(|home| dir == home))
}

/// Returns the nearest of `start` and its ancestors within `scope` holding any of `manifests`.
fn owner<'a>(start: &'a Path, scope: &Path, manifests: &[&str]) -> Option<&'a Path> {
    ancestors_in_scope(start, scope).find(|path| any(path, manifests))
}

/// Returns the directory holding `path`'s trailing components when their
/// names equal `names`, outermost first; `"*"` matches any name.
fn layout<'a>(mut path: &'a Path, names: &[&str]) -> Option<&'a Path> {
    for name in names.iter().rev() {
        if *name != "*" && path.file_name()? != *name {
            return None;
        }
        path = path.parent()?;
    }
    Some(path)
}

/// Returns the file type at `dir/name`, rejecting missing or symlinked components.
///
/// The scanner already reached `dir` without following links, so only the
/// components of `name` itself are inspected.
fn evidence(dir: &Path, name: &str) -> Option<std::fs::FileType> {
    let mut current = dir.to_owned();
    let mut kind = None;
    for component in Path::new(name).components() {
        current.push(component);
        let ty = current.symlink_metadata().ok()?.file_type();
        if ty.is_symlink() {
            return None;
        }
        kind = Some(ty);
    }
    kind
}

/// Like [`file()`], for a project-relative source path.
fn regular_relative(dir: &Path, path: &Path) -> bool {
    path.to_str().is_some_and(|name| file(dir, name))
}

/// Returns true when `name` resolves to a regular file beneath `dir`.
pub(crate) fn file(dir: &Path, name: &str) -> bool {
    evidence(dir, name).is_some_and(|kind| kind.is_file())
}

/// Returns true when `name` resolves to a directory beneath `dir`.
fn directory(dir: &Path, name: &str) -> bool {
    evidence(dir, name).is_some_and(|kind| kind.is_dir())
}

/// Searches `dir` and `depth` levels below it for a `wanted` regular file.
fn holds(dir: &Path, wanted: impl Fn(&Path) -> bool + Copy, depth: u8) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let path = entry.path();
            entry.file_type().is_ok_and(|kind| {
                (kind.is_file() && wanted(&path))
                    || (kind.is_dir() && depth > 0 && holds(&path, wanted, depth - 1))
            })
        })
    })
}

/// Reads a regular UTF-8 file of at most `limit` bytes.
fn read_text(path: &Path, limit: u64) -> Option<String> {
    String::from_utf8(read_regular(path, limit)?).ok()
}

/// Parses a regular JSON file of at most `limit` bytes.
fn read_json(path: &Path, limit: u64) -> Option<serde_json::Value> {
    serde_json::from_slice(&read_regular(path, limit)?).ok()
}

/// What was last parsed from a file that many outputs share, such as a lockfile.
struct Last<T>(Mutex<Option<(Vec<u8>, Arc<T>)>>);

impl<T> Last<T> {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// Reads a regular file of at most `limit` bytes, and parses it unless it is the same
    /// as the last one, byte for byte.
    fn read(
        &self,
        path: &Path,
        limit: u64,
        parse: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Option<Arc<T>> {
        let bytes = read_regular(path, limit)?;
        let mut last = self.0.lock().ok()?;
        if let Some((_, parsed)) = last.as_ref().filter(|(parsed, _)| *parsed == bytes) {
            return Some(Arc::clone(parsed));
        }
        let parsed = Arc::new(parse(&bytes)?);
        *last = Some((bytes, Arc::clone(&parsed)));
        Some(parsed)
    }
}

/// Tests for a regular file beneath `dir`, or a directory when `name` ends in `/`.
/// In `NAME=TEXT` the file must also begin with `TEXT`; a component `*SUFFIX`
/// stands for every name that ends in `SUFFIX`.
pub(crate) fn marker(dir: &Path, name: &str) -> bool {
    let end = name.find(['/', '=']).unwrap_or(name.len());
    let (component, rest) = name.split_at(end);
    let matches = |path: &Path| {
        path.symlink_metadata()
            .is_ok_and(|found| match rest.split_at_checked(1) {
                None => found.is_file(),
                Some(("=", text)) => found.is_file() && begins_with(path, text.as_bytes()),
                Some((_, below)) => found.is_dir() && (below.is_empty() || marker(path, below)),
            })
    };
    let Some(suffix) = component.strip_prefix('*') else {
        return matches(&dir.join(component));
    };
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let name = entry.file_name();
            name.as_encoded_bytes().ends_with(suffix.as_bytes()) && matches(&entry.path())
        })
    })
}

/// Tests whether the regular file at `path` begins with `text`.
fn begins_with(path: &Path, text: &[u8]) -> bool {
    file::read_prefix(path, text.len()).is_some_and(|start| start == text)
}

/// Whether `path` is a package that installs an application, by its name.
fn installer(path: &Path) -> bool {
    let kinds = [
        ".dmg",
        ".pkg",
        ".msi",
        ".exe",
        ".deb",
        ".rpm",
        ".AppImage",
        ".flatpak",
    ];
    path.file_name()
        .is_some_and(|name| kinds.iter().any(|kind| ends_with_ci(name, kind)))
}

/// Returns true if any [`marker`] exists beneath `dir`.
fn any(dir: &Path, markers: &[&str]) -> bool {
    markers.iter().any(|name| marker(dir, name))
}

/// Returns true if every [`marker`] exists beneath `dir`.
fn all(dir: &Path, markers: &[&str]) -> bool {
    markers.iter().all(|name| marker(dir, name))
}
