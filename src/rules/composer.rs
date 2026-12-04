//! Recognizes Composer dependency installs and PHPUnit caches.
use super::{Context, Match, ancestors_in_scope, any, file};
use std::{ffi::OsStr, path::Path};

pub(super) const MANIFESTS: &[&str] = &["composer.json"];

/// Matches PHPUnit's result cache directory.
pub(super) fn phpunit(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == ".phpunit.cache"
        && file(ctx.parent, "composer.json")
        && any(ctx.parent, &["phpunit.xml", "phpunit.xml.dist"])
        && file(ctx.output, "test-results"))
    .then(|| Match::build("rerun the PHPUnit test suite"))
}

/// Matches Composer's installed vendor tree in its configured location.
/// Called only after terminal dispatch has confirmed Composer output markers.
pub(super) fn vendor_claimed(ctx: &Context<'_>) -> Option<Match> {
    let (parent, output, scope) = (ctx.parent, ctx.output, ctx.scope);
    if !output.starts_with(scope) {
        return None;
    }
    let project = ancestors_in_scope(parent, scope).find(|p| file(p, "composer.json"))?;
    if !file(project, "composer.lock") {
        return None;
    }
    let configured = match std::env::var_os("COMPOSER_VENDOR_DIR") {
        Some(value) => std::path::PathBuf::from(value),
        None => configured_vendor_dir(project)?,
    };
    let project = project.canonicalize().ok()?;
    let candidate = output.canonicalize().ok()?;
    if !is_safe_vendor_dir(&configured) {
        return None;
    }
    let expected = project.join(configured);
    // Compare literal components under the canonical owner, not a redirected config path.
    (expected.starts_with(&project) && expected == candidate)
        .then(|| Match::cache("composer install"))
}

/// Reject empty and traversing vendor-directory overrides before joining paths.
fn is_safe_vendor_dir(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && !path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
}

pub(super) fn has_output_markers(output: &Path) -> bool {
    file(output, "composer/installed.json")
}

const MANIFEST_LIMIT: u64 = 256 * 1024;

fn configured_vendor_dir(project: &Path) -> Option<std::path::PathBuf> {
    let path = project.join("composer.json");
    let bytes = crate::file_io::read_regular(&path, MANIFEST_LIMIT)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value.as_object()?;
    if let Some(config) = value.get("config") {
        config.as_object()?;
    }
    match value.pointer("/config/vendor-dir") {
        Some(value) => value.as_str().map(Into::into),
        None => Some("vendor".into()),
    }
}

/// Identifies the legacy PHPUnit result cache for manual review.
pub(super) fn review_file(name: &OsStr) -> bool {
    name == ".phpunit.result.cache"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::recognize;
    use std::fs;

    #[test]
    fn legacy_phpunit_cache_is_review_only() {
        assert!(review_file(OsStr::new(".phpunit.result.cache")));
        assert!(!review_file(OsStr::new("phpunit.xml")));
        assert!(!review_file(OsStr::new("test-results")));
    }

    #[test]
    fn phpunit_requires_configuration_and_test_result_cache() {
        let project = tempfile::tempdir().unwrap();
        let parent = project.path();
        let output = parent.join(".phpunit.cache");
        fs::create_dir(&output).unwrap();
        fs::write(parent.join("composer.json"), "{}").unwrap();
        fs::write(output.join("test-results"), "").unwrap();
        let ctx = Context {
            parent,
            output: &output,
            name: ".phpunit.cache",
            scope: parent,
        };
        assert_eq!(phpunit(&ctx), None);
        fs::write(parent.join("phpunit.xml.dist"), "<phpunit/>").unwrap();
        assert_eq!(
            phpunit(&ctx),
            Some(Match::build("rerun the PHPUnit test suite"))
        );
        fs::remove_file(output.join("test-results")).unwrap();
        fs::create_dir(output.join("test-results")).unwrap();
        assert_eq!(phpunit(&ctx), None);
    }

    #[test]
    fn static_vendor_dir_override_requires_markers_and_rejects_traversal() {
        let project = tempfile::tempdir().unwrap();
        let parent = project.path().canonicalize().unwrap();
        let output = parent.join("deps");
        fs::create_dir_all(output.join("composer")).unwrap();
        fs::write(
            parent.join("composer.json"),
            r#"{"config":{"vendor-dir":"deps"}}"#,
        )
        .unwrap();
        fs::write(parent.join("composer.lock"), "{}").unwrap();
        assert_eq!(recognize(&parent, &output).unwrap(), None);
        fs::write(output.join("composer/installed.json"), "{}").unwrap();
        assert_eq!(
            recognize(&parent, &output).unwrap(),
            Some(Match::cache("composer install"))
        );

        let cargo_marker = output.join(".rustc_info.json");
        fs::write(&cargo_marker, "{}").unwrap();
        assert_eq!(recognize(&parent, &output).unwrap(), None);
        fs::remove_file(cargo_marker).unwrap();

        fs::write(
            parent.join("composer.json"),
            r#"{"config":{"vendor-dir":"../outside"}}"#,
        )
        .unwrap();
        assert_eq!(recognize(&parent, &output).unwrap(), None);
    }
}
