//! Recognizes Composer dependency installs and PHPUnit caches.
use super::{Context, Match, any, file};
use std::{ffi::OsStr, fs, io::Read, path::Path};

/// Matches Composer's installed vendor tree or PHPUnit's result cache directory.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    if ctx.name == ".phpunit.cache"
        && file(ctx.parent, "composer.json")
        && any(ctx.parent, &["phpunit.xml", "phpunit.xml.dist"])
        && file(ctx.output, "test-results")
    {
        return Ok(Some(Match::build("rerun the PHPUnit test suite")));
    }

    Ok(None)
}

pub(super) fn recognize_scoped(parent: &Path, output: &Path, scope: &Path) -> Option<Match> {
    if !output.starts_with(scope) || !file(output, "composer/installed.json") {
        return None;
    }
    let project = parent
        .ancestors()
        .take_while(|p| p.starts_with(scope))
        .find(|p| file(p, "composer.json"))?;
    if !file(project, "composer.lock") {
        return None;
    }
    let configured = match std::env::var_os("COMPOSER_VENDOR_DIR") {
        Some(value) => std::path::PathBuf::from(value),
        None => configured_vendor_dir(project)?,
    };
    let project = project.canonicalize().ok()?;
    let candidate = output.canonicalize().ok()?;
    if configured.as_os_str().is_empty()
        || configured
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let expected = project.join(configured);
    // Compare literal components under the canonical owner, not a redirected config path.
    (expected.starts_with(&project) && expected == candidate)
        .then(|| Match::cache("composer install"))
}

pub(super) fn has_output_markers(output: &Path) -> bool {
    file(output, "composer/installed.json")
}

const MANIFEST_LIMIT: u64 = 256 * 1024;

fn configured_vendor_dir(project: &Path) -> Option<std::path::PathBuf> {
    let path = project.join("composer.json");
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > MANIFEST_LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MANIFEST_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MANIFEST_LIMIT {
        return None;
    }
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
        };
        assert_eq!(recognize(&ctx).unwrap(), None);
        fs::write(parent.join("phpunit.xml.dist"), "<phpunit/>").unwrap();
        assert_eq!(
            recognize(&ctx).unwrap(),
            Some(Match::build("rerun the PHPUnit test suite"))
        );
        fs::remove_file(output.join("test-results")).unwrap();
        fs::create_dir(output.join("test-results")).unwrap();
        assert_eq!(recognize(&ctx).unwrap(), None);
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
        assert_eq!(recognize_scoped(&parent, &output, &parent), None);
        fs::write(output.join("composer/installed.json"), "{}").unwrap();
        assert_eq!(
            recognize_scoped(&parent, &output, &parent),
            Some(Match::cache("composer install"))
        );

        fs::write(
            parent.join("composer.json"),
            r#"{"config":{"vendor-dir":"../outside"}}"#,
        )
        .unwrap();
        assert_eq!(recognize_scoped(&parent, &output, &parent), None);
    }
}
