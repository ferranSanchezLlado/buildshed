//! Composer dependency installs and PHPUnit result caches.
use super::{Context, Match, any, file, owner};
use std::path::{Component, Path, PathBuf};

const MANIFEST_LIMIT: u64 = 256 * 1024;

/// Matches PHPUnit's result cache directory.
pub(super) fn phpunit(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == ".phpunit.cache"
        && file(ctx.parent, "composer.json")
        && any(ctx.parent, &["phpunit.xml", "phpunit.xml.dist"])
        && file(ctx.output, "test-results"))
    .then(|| Match::build("rerun the PHPUnit test suite"))
}

/// Detects Composer's install record, which claims the candidate for [`vendor`].
pub(super) fn has_output_markers(output: &Path) -> bool {
    file(output, "composer/installed.json")
}

/// Matches a locked project's installed vendor tree at its configured location.
pub(super) fn vendor(ctx: &Context<'_>) -> Option<Match> {
    if !ctx.output.starts_with(ctx.scope) {
        return None;
    }
    let project = owner(ctx.parent, ctx.scope, &["composer.json"])?;
    if !file(project, "composer.lock") {
        return None;
    }
    let configured = match std::env::var_os("COMPOSER_VENDOR_DIR") {
        Some(value) => PathBuf::from(value),
        None => configured_vendor_dir(project)?,
    };
    let project = project.canonicalize().ok()?;
    let candidate = ctx.output.canonicalize().ok()?;
    // Reject empty and traversing overrides before joining paths.
    if configured.as_os_str().is_empty()
        || configured.components().any(|c| c == Component::ParentDir)
    {
        return None;
    }
    let expected = project.join(configured);
    // Compare literal components under the canonical owner, not a redirected config path.
    (expected.starts_with(&project) && expected == candidate)
        .then(|| Match::cache("composer install"))
}

/// Reads `config.vendor-dir` from `composer.json`, defaulting to `vendor`.
fn configured_vendor_dir(project: &Path) -> Option<PathBuf> {
    let bytes = crate::fs::read_regular(&project.join("composer.json"), MANIFEST_LIMIT)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::recognize;
    use std::fs;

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
        assert_eq!(recognize(&output, &parent).unwrap(), None);
        fs::write(output.join("composer/installed.json"), "{}").unwrap();
        assert_eq!(
            recognize(&output, &parent).unwrap().map(|found| found.rule),
            Some(Match::cache("composer install"))
        );

        let cargo_marker = output.join(".rustc_info.json");
        fs::write(&cargo_marker, "{}").unwrap();
        assert_eq!(recognize(&output, &parent).unwrap(), None);
        fs::remove_file(cargo_marker).unwrap();

        fs::write(
            parent.join("composer.json"),
            r#"{"config":{"vendor-dir":"../outside"}}"#,
        )
        .unwrap();
        assert_eq!(recognize(&output, &parent).unwrap(), None);
    }
}
