//! Filename hints for manual review. These predicates never authorize removal.
use super::{cargo, composer, dotnet, microsoft_project, node, powershell, python};
use std::{ffi::OsStr, path::Path};

/// Filename filters selected for a directory based on its project context.
pub(crate) struct ReviewFiles(Vec<fn(&OsStr) -> bool>);

impl ReviewFiles {
    /// Returns whether a name merits review; a valid generic tag is never a removal rule.
    pub(crate) fn matches(&self, dir: &Path, name: &OsStr) -> bool {
        name == ".DS_Store"
            || name.eq_ignore_ascii_case("Thumbs.db")
            || self.0.iter().any(|matches| matches(name))
            || (name == "CACHEDIR.TAG" && python::has_valid_tag(dir).unwrap_or(false))
    }
}

/// Selects review-only filename filters using directory markers and its path.
pub(crate) fn for_directory<'a>(
    dir: &Path,
    names: impl Iterator<Item = &'a OsStr> + Clone,
) -> ReviewFiles {
    let has = |markers: &[&str]| {
        names
            .clone()
            .any(|name| markers.iter().any(|marker| name == *marker))
    };
    let mut filters: Vec<fn(&OsStr) -> bool> = Vec::new();
    if names.clone().any(powershell::test_suite) {
        filters.push(powershell::test_report);
    }
    if has(&["Cargo.toml"]) {
        filters.push(cargo::review_file);
    }
    if has(&["composer.json"]) {
        filters.push(composer::review_file);
    }
    if has(&["package.json", "tsconfig.json"]) {
        filters.push(node::review_file);
    }
    if dir.ends_with("TestResults") || names.clone().any(microsoft_project) {
        filters.push(dotnet::review_file);
    }
    if has(&[
        "pyproject.toml",
        "requirements.txt",
        "setup.cfg",
        "setup.py",
        "pytest.ini",
        ".coveragerc",
    ]) {
        filters.push(python::review_file);
    }
    if dir.ends_with(".ipynb_checkpoints") {
        filters.push(|name| name.as_encoded_bytes().ends_with(b"-checkpoint.ipynb"));
    }
    ReviewFiles(filters)
}
