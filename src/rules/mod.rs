//! Tool-specific output signatures. Register each recognizer and its nested
//! project markers in [`RULES`]; a match still needs [`crate::removal`] checks.
//!
//! Use [`Match::build`] when a nested project must survive, or [`Match::cache`]
//! when project manifests are expected contents (e.g. installed dependencies).

use std::{ffi::OsStr, path::Path};

mod autoconf;
mod bundler;
mod cargo;
mod catalog;
mod cmake;
mod composer;
mod dart;
mod dotnet;
mod go;
mod ide;
mod julia;
mod jvm;
mod native_extra;
mod node;
mod package_store;
mod powershell;
mod pre_commit;
mod python;
mod python_cache;
mod python_tools;
mod r;
pub(crate) mod review;
mod swift;
mod terraform;

#[cfg(test)]
mod tests;

/// Candidate paths and the active scan root passed to an output recognizer.
struct Context<'a> {
    parent: &'a Path,
    output: &'a Path,
    name: &'a str,
    scope: &'a Path,
}

/// Yields `start` and its ancestors while they remain within `scope`, inclusive.
pub(crate) fn ancestors_in_scope<'a>(
    start: &'a Path,
    scope: &'a Path,
) -> impl Iterator<Item = &'a Path> {
    start
        .ancestors()
        .take_while(move |path| path.starts_with(scope))
}

#[derive(Debug, PartialEq)]
pub(crate) struct Match {
    /// Short command or action that can recreate the matched output.
    pub(crate) hint: &'static str,
    /// Whether nested project manifests must be protected or included.
    pub(crate) nested_projects: NestedProjectPolicy,
}

/// How removal treats project manifests found inside a matched output.
#[derive(Debug, PartialEq)]
pub(crate) enum NestedProjectPolicy {
    /// A nested manifest protects the entire enclosing output from removal.
    Protect,
    /// Treat nested manifests as expected cache contents.
    IncludeContents,
}

impl Match {
    /// Build output can be recreated, but nested projects remain protected.
    pub(crate) fn build(hint: &'static str) -> Self {
        Self {
            hint,
            nested_projects: NestedProjectPolicy::Protect,
        }
    }

    /// Dependency/cache contents may include manifests belonging to installed packages.
    pub(crate) fn cache(hint: &'static str) -> Self {
        Self {
            hint,
            nested_projects: NestedProjectPolicy::IncludeContents,
        }
    }
}

type Recognizer = for<'a> fn(&Context<'a>) -> crate::Result<Option<Match>>;

/// A recognizer and the exact manifest names it contributes to project protection.
struct Rule {
    recognize: Recognizer,
    manifests: &'static [&'static str],
    claims: Option<fn(&Path) -> bool>,
}

impl Rule {
    const fn new(recognize: Recognizer, manifests: &'static [&'static str]) -> Self {
        Self {
            recognize,
            manifests,
            claims: None,
        }
    }

    /// Once the marker claims a candidate, even a no-match stops dispatch.
    const fn terminal(
        claims: fn(&Path) -> bool,
        recognize: Recognizer,
        manifests: &'static [&'static str],
    ) -> Self {
        Self {
            recognize,
            manifests,
            claims: Some(claims),
        }
    }
}

// Configured outputs can collide with conventional names. The first match,
// error, or terminal marker claim ends dispatch.
const RULES: &[Rule] = &[
    Rule::terminal(
        cargo::has_output_markers,
        cargo::recognize_claimed,
        cargo::MANIFESTS,
    ),
    Rule::terminal(
        composer::has_output_markers,
        |ctx| Ok(composer::vendor_claimed(ctx)),
        composer::MANIFESTS,
    ),
    Rule::new(|ctx| Ok(composer::phpunit(ctx)), &[]),
    Rule::new(|ctx| Ok(node::tool_cache(ctx)), &[]),
    Rule::new(|ctx| Ok(package_store::recognize(ctx)), &[]),
    Rule::new(|ctx| Ok(cmake::configured(ctx)), &[]),
    Rule::new(julia::recognize, julia::MANIFESTS),
    Rule::new(terraform::recognize, terraform::MANIFESTS),
    Rule::new(|ctx| Ok(pre_commit::recognize(ctx)), pre_commit::MANIFESTS),
    Rule::new(native_extra::recognize, native_extra::MANIFESTS),
    Rule::new(ide::recognize, ide::MANIFESTS),
    Rule::new(|ctx| Ok(catalog::recognize(ctx)), catalog::MANIFESTS),
    Rule::new(python_cache::recognize, &[]),
    Rule::new(|ctx| Ok(jvm::maven(ctx)), &[]),
    Rule::new(|ctx| Ok(python_tools::recognize(ctx)), &[]),
    Rule::new(jvm::recognize, jvm::MANIFESTS),
    Rule::new(cmake::recognize, cmake::MANIFESTS),
    Rule::new(dotnet::recognize, &[]),
    Rule::new(swift::recognize, swift::MANIFESTS),
    Rule::new(autoconf::recognize, autoconf::MANIFESTS),
    Rule::new(node::recognize, node::MANIFESTS),
    Rule::new(python::recognize, python::MANIFESTS),
    Rule::new(go::recognize, go::MANIFESTS),
    Rule::new(bundler::recognize, bundler::MANIFESTS),
    Rule::new(dart::recognize, dart::MANIFESTS),
    Rule::new(r::recognize, r::MANIFESTS),
];

/// Returns the first tool-specific match for an output path, if any.
/// Recognize using only project/config ancestry at or below the active scan root.
pub(crate) fn recognize_in_scope(
    parent: &Path,
    output: &Path,
    scope: &Path,
) -> crate::Result<Option<Match>> {
    let Some(name) = output.file_name() else {
        return Ok(None);
    };
    let name = name.to_string_lossy();
    let ctx = Context {
        parent,
        output,
        name: &name,
        scope,
    };
    for rule in RULES {
        if let Some(claims) = rule.claims {
            if claims(output) {
                return (rule.recognize)(&ctx);
            }
        } else if let Some(found) = (rule.recognize)(&ctx)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

#[cfg(test)]
pub(crate) fn recognize(parent: &Path, output: &Path) -> crate::Result<Option<Match>> {
    recognize_in_scope(parent, output, parent)
}

/// Reports whether a filename is a recognized project manifest.
pub(crate) fn is_project_manifest(name: &OsStr) -> bool {
    RULES
        .iter()
        .flat_map(|rule| rule.manifests)
        .any(|manifest| name == *manifest)
        || microsoft_project(name)
        || matches!(name, n if n == "Makefile" || n == "makefile" || n == "GNUmakefile")
}

/// Tests whether a filename has a known .NET project-file suffix.
fn microsoft_project(name: &OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    [b".csproj".as_slice(), b".fsproj", b".vbproj", b".vcxproj"]
        .iter()
        .any(|ext| {
            bytes.len() >= ext.len() && bytes[bytes.len() - ext.len()..].eq_ignore_ascii_case(ext)
        })
}

// The scanner already reached `dir` without following links. Inspect only
// the additional components of the signature, including its final marker.
/// Returns the file type at a marker path, rejecting missing or symlinked components.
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

/// Check a project-relative source path one component at a time without following links.
pub(crate) fn regular_relative(dir: &Path, path: &Path) -> bool {
    path.to_str().is_some_and(|name| file(dir, name))
}

/// Returns true when `name` resolves to a regular file beneath `dir`.
fn file(dir: &Path, name: &str) -> bool {
    evidence(dir, name).is_some_and(|kind| kind.is_file())
}

/// Returns true when `name` resolves to a directory beneath `dir`.
fn directory(dir: &Path, name: &str) -> bool {
    evidence(dir, name).is_some_and(|kind| kind.is_dir())
}

/// Returns true if any named regular-file marker exists beneath `dir`.
fn any(dir: &Path, names: &[&str]) -> bool {
    names.iter().any(|name| file(dir, name))
}
