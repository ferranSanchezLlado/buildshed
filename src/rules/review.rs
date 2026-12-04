//! Filename hints for manual review. These predicates never authorize removal.
use super::{ends_with_ci, microsoft_project, python};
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
    if names.clone().any(pester_suite) {
        filters.push(pester_report);
    }
    if has(&["Cargo.toml"]) {
        filters.push(cargo_file);
    }
    if has(&["composer.json"]) {
        filters.push(composer_file);
    }
    if has(&["package.json", "tsconfig.json"]) {
        filters.push(node_file);
    }
    if dir.ends_with("TestResults") || names.clone().any(microsoft_project) {
        filters.push(dotnet_file);
    }
    if has(&[
        "pyproject.toml",
        "requirements.txt",
        "setup.cfg",
        "setup.py",
        "pytest.ini",
        ".coveragerc",
    ]) {
        filters.push(python_file);
    }
    if dir.ends_with(".ipynb_checkpoints") {
        filters.push(|name| name.as_encoded_bytes().ends_with(b"-checkpoint.ipynb"));
    }
    ReviewFiles(filters)
}

/// Returns whether a filename has the conventional Pester test-script suffix.
fn pester_suite(name: &OsStr) -> bool {
    ends_with_ci(name, ".tests.ps1")
}

/// Returns whether a filename is the Pester test report.
fn pester_report(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case("TestResults.xml")
}

/// Cargo coverage artifacts are useful but not safe to remove automatically.
/// Applied only in a directory with a Cargo.toml.
fn cargo_file(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension == "profraw")
}

/// Identifies the legacy PHPUnit result cache.
fn composer_file(name: &OsStr) -> bool {
    name == ".phpunit.result.cache"
}

/// Identifies lint caches and TypeScript incremental state.
fn node_file(name: &OsStr) -> bool {
    name == ".eslintcache"
        || name == ".stylelintcache"
        || name.as_encoded_bytes().ends_with(b".tsbuildinfo")
}

/// Identifies .NET test-result and binary-log files.
fn dotnet_file(name: &OsStr) -> bool {
    [".trx", ".binlog"]
        .iter()
        .any(|suffix| ends_with_ci(name, suffix))
}

/// Identifies conventional Python coverage and test reports. Keep this
/// filename-only and narrow to conventional outputs.
fn python_file(name: &OsStr) -> bool {
    matches!(
        name.to_str(),
        Some(".coverage" | "coverage.xml" | "junit.xml" | "pytest.xml")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pester_review_markers_are_case_insensitive_and_narrow() {
        assert!(pester_suite(OsStr::new("Build.Tests.PS1")));
        assert!(!pester_suite(OsStr::new("Build.ps1")));
        assert!(pester_report(OsStr::new("testresults.XML")));
        assert!(!pester_report(OsStr::new("results.xml")));
    }

    #[test]
    fn profraw_is_review_only() {
        assert!(cargo_file(OsStr::new("default_123.profraw")));
        assert!(!cargo_file(OsStr::new("default.profdata")));
        assert!(!cargo_file(OsStr::new("snapshot.profraw.backup")));
        assert!(!cargo_file(OsStr::new("Cargo.toml")));
    }

    #[test]
    fn legacy_phpunit_cache_is_review_only() {
        assert!(composer_file(OsStr::new(".phpunit.result.cache")));
        assert!(!composer_file(OsStr::new("phpunit.xml")));
        assert!(!composer_file(OsStr::new("test-results")));
    }

    #[test]
    fn named_lint_caches_and_incremental_typescript_state_are_review_only() {
        for name in [".eslintcache", ".stylelintcache", "tsconfig.tsbuildinfo"] {
            assert!(node_file(OsStr::new(name)));
        }
        for name in ["eslint.config.js", "stylelint.config.js", "tsbuildinfo.txt"] {
            assert!(!node_file(OsStr::new(name)));
        }
    }

    #[test]
    fn build_logs_are_narrow_review_only_markers() {
        assert!(dotnet_file(OsStr::new("test-results.TRX")));
        assert!(dotnet_file(OsStr::new("build.BINLOG")));
        assert!(!dotnet_file(OsStr::new("application.dll")));
        assert!(!dotnet_file(OsStr::new("notes.trx.backup")));
    }
}
