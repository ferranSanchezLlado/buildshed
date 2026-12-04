//! Tool-specific output signatures. Register each recognizer in [`RULES`] and
//! project markers in [`PROJECT_MANIFESTS`]; a match still needs [`crate::removal`] checks.
//!
//! Use [`Match::build`] when a nested project must survive, or [`Match::cache`]
//! when project manifests are expected contents (e.g. installed dependencies).

use std::{ffi::OsStr, path::Path};

mod bazel_zig;
mod beam;
mod bundler;
mod cargo;
mod catalog;
mod cmake;
mod composer;
mod dart;
mod dotnet;
pub(crate) mod file;
mod ide;
mod julia;
mod jvm;
mod node;
mod npm_cache;
mod pre_commit;
mod python;
mod python_cache;
mod python_tools;
pub(crate) mod review;
mod terraform;

#[cfg(test)]
mod tests;

/// Candidate paths and the active scan root passed to an output recognizer.
struct Context<'a> {
    /// `output.parent()`, kept for brevity.
    parent: &'a Path,
    output: &'a Path,
    name: &'a str,
    scope: &'a Path,
}

/// Yields `start` and its ancestors while they remain within `scope`, inclusive.
pub(crate) fn ancestors_in_scope<'a>(
    start: &'a Path,
    scope: &Path,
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

enum Rule {
    /// A match or an error ends dispatch.
    Check(Recognizer),
    /// Once the marker claims a candidate, even a no-match ends dispatch.
    Terminal(fn(&Path) -> bool, Recognizer),
    /// A fixed signature; a match ends dispatch.
    Entry(catalog::Entry),
}

impl Rule {
    const fn build(
        output: &'static str,
        manifests: &'static [&'static str],
        markers: &'static [&'static str],
        hint: &'static str,
    ) -> Self {
        Self::Entry(catalog::Entry {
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
        Self::Entry(catalog::Entry {
            output,
            manifests,
            markers,
            hint,
            kind: Match::cache,
        })
    }
}

// Configured outputs can collide with conventional names. The first match,
// error, or terminal marker claim ends dispatch.
const RULES: &[Rule] = &[
    Rule::Terminal(cargo::has_output_markers, cargo::recognize_claimed),
    Rule::Terminal(composer::has_output_markers, composer::vendor_claimed),
    Rule::Check(composer::phpunit),
    Rule::Check(node::tool_cache),
    Rule::Check(npm_cache::recognize),
    Rule::Check(cmake::configured),
    Rule::Check(julia::recognize),
    Rule::Check(terraform::recognize),
    Rule::Check(pre_commit::recognize),
    Rule::Check(bazel_zig::recognize),
    Rule::Check(ide::recognize),
    Rule::Check(beam::mix),
    Rule::Check(beam::rebar),
    Rule::Check(jvm::gradle_cleanup),
    Rule::build(
        "build",
        &["meson.build"],
        &["meson-private/coredata.dat", "build.ninja"],
        "meson setup and compile",
    ),
    Rule::build(
        "_build",
        &["dune-project"],
        &[".db", ".digest-db"],
        "dune build",
    ),
    Rule::build(
        "dist-newstyle",
        &["cabal.project"],
        &["cache/plan.json", "cache/compiler"],
        "cabal build",
    ),
    Rule::Check(python_cache::recognize),
    Rule::Check(jvm::maven),
    Rule::Check(python_tools::recognize),
    Rule::build("target", &["build.sbt"], &["streams/"], "sbt compile"),
    Rule::Check(jvm::gradle),
    Rule::build(
        "build",
        &["CMakeLists.txt"],
        &["CMakeCache.txt"],
        cmake::HINT,
    ),
    Rule::build("out", &["CMakeLists.txt"], &["CMakeCache.txt"], cmake::HINT),
    Rule::Check(cmake::installed),
    Rule::Check(dotnet::recognize),
    // SwiftPM: a build database marks a cache, before the build-output check.
    Rule::cache(".build", &["Package.swift"], &["build.db"], "swift build"),
    Rule::build(
        ".build",
        &["Package.swift"],
        &["workspace-state.json", "debug.yaml"],
        "swift build",
    ),
    Rule::cache(
        "autom4te.cache",
        &["configure.ac", "configure.in"],
        &["requests"],
        "autoreconf with the project's options",
    ),
    Rule::Check(node::recognize),
    Rule::Check(python::recognize),
    Rule::cache("vendor", &["go.mod"], &["modules.txt"], "go mod vendor"),
    Rule::Check(bundler::recognize),
    Rule::Check(dart::recognize),
    Rule::cache(
        "*.Rcheck",
        &["DESCRIPTION"],
        &["00check.log"],
        "R CMD check",
    ),
];

/// Returns the first tool-specific match for an output path, if any.
/// Recognize using only project/config ancestry at or below the active scan root.
pub(crate) fn recognize(output: &Path, scope: &Path) -> crate::Result<Option<Match>> {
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
    for rule in RULES {
        let found = match rule {
            Rule::Check(recognize) => recognize(&ctx)?,
            Rule::Terminal(claims, recognize) if claims(output) => return recognize(&ctx),
            Rule::Terminal(..) => None,
            Rule::Entry(entry) => entry.recognize(&ctx),
        };
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

/// Exact filenames that mark a project; a nested one protects build output.
const PROJECT_MANIFESTS: &[&str] = &[
    // Rust, PHP, Julia, Terraform, pre-commit
    "Cargo.toml",
    "composer.json",
    "Project.toml",
    "JuliaProject.toml",
    ".terraform.lock.hcl",
    ".pre-commit-config.yaml",
    // Bazel, Zig, Xcode
    "MODULE.bazel",
    "REPO.bazel",
    "WORKSPACE.bazel",
    "WORKSPACE",
    "build.zig",
    "build.zig.zon",
    "project.pbxproj",
    "contents.xcworkspacedata",
    // Meson, OCaml, Gradle, Haskell, Elixir/Erlang, Clojure, SCons, Ant, Waf
    "meson.build",
    "dune-project",
    "settings.gradle",
    "settings.gradle.kts",
    "cabal.project",
    "stack.yaml",
    "mix.exs",
    "rebar.config",
    "deps.edn",
    "project.clj",
    "SConstruct",
    "build.xml",
    "wscript",
    // JVM, CMake, Swift, Autoconf
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "build.sbt",
    "CMakeLists.txt",
    "Package.swift",
    "configure.ac",
    "configure.in",
    // Node, Python, Go, Ruby, Dart, R
    "package.json",
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "go.mod",
    "Gemfile",
    "pubspec.yaml",
    "DESCRIPTION",
];

/// Reports whether a filename is a recognized project manifest.
pub(crate) fn is_project_manifest(name: &OsStr) -> bool {
    PROJECT_MANIFESTS.iter().any(|manifest| name == *manifest)
        || microsoft_project(name)
        || matches!(name, n if n == "Makefile" || n == "makefile" || n == "GNUmakefile")
}

/// Tests whether a filename has a known .NET project-file suffix.
fn microsoft_project(name: &OsStr) -> bool {
    [".csproj", ".fsproj", ".vbproj", ".vcxproj"]
        .iter()
        .any(|ext| ends_with_ci(name, ext))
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
