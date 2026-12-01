//! Recognizes Composer dependency installs and PHPUnit caches.
use super::{Context, Match, any, file};
use std::ffi::OsStr;

/// Composer project marker.
pub(super) const MANIFESTS: &[&str] = &["composer.json"];

/// Matches Composer's installed vendor tree or PHPUnit's result cache directory.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    if ctx.name == ".phpunit.cache"
        && file(ctx.parent, "composer.json")
        && any(ctx.parent, &["phpunit.xml", "phpunit.xml.dist"])
        && file(ctx.output, "test-results")
    {
        return Ok(Some(Match::build("rerun the PHPUnit test suite")));
    }

    Ok((ctx.name == "vendor"
        && file(ctx.parent, "composer.lock")
        && file(ctx.parent, "composer.json")
        && file(ctx.output, "composer/installed.json"))
    .then(|| Match::cache("composer install")))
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
}
