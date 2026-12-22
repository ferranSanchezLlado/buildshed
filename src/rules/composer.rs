//! Composer dependency installs and PHPUnit result caches.
use super::{Context, Match, any, file, owner};
use crate::protection::Protection;
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
};

const MANIFEST_LIMIT: u64 = 256 * 1024;
const INSTALLED_LIMIT: u64 = 16 * 1024 * 1024;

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
    (expected.starts_with(&project) && expected == candidate).then(|| {
        let install = Match::cache("composer install");
        if only_installed_packages(ctx.output) {
            install
        } else {
            install.protected(Protection::UnexpectedEntry)
        }
    })
}

/// Tests that every directory in `vendor` belongs to a package of the install
/// record, and that no PHP file but Composer's own lies beside them. A project
/// may keep its own code there, above all when `vendor-dir` is, say, `lib`.
fn only_installed_packages(vendor: &Path) -> bool {
    let record = vendor.join("composer/installed.json");
    let Some(record) = crate::fs::read_regular(&record, INSTALLED_LIMIT)
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    else {
        return false;
    };
    // Composer 1 wrote the bare list.
    let packages = record.get("packages").unwrap_or(&record).as_array();
    let names: HashSet<String> = packages
        .into_iter()
        .flatten()
        .filter_map(|package| Some(package.get("name")?.as_str()?.to_ascii_lowercase()))
        .collect();
    let list = |dir: &Path| -> std::io::Result<Vec<_>> {
        std::fs::read_dir(dir)?
            .map(|entry| {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                Ok((name, entry.path(), entry.file_type()?.is_dir()))
            })
            .collect()
    };
    let known = || -> std::io::Result<bool> {
        for (vendor, path, is_dir) in list(vendor)? {
            let expected = match vendor.as_str() {
                "composer" | "bin" | "autoload.php" | "autoload_runtime.php" => true,
                _ if is_dir => {
                    let prefix = format!("{vendor}/");
                    names.iter().any(|name| name.starts_with(&prefix))
                        && list(&path)?.iter().all(|(name, _, is_dir)| {
                            !is_dir || names.contains(&(prefix.clone() + name))
                        })
                }
                _ => !vendor.ends_with(".php"),
            };
            if !expected {
                return Ok(false);
            }
        }
        Ok(true)
    };
    known().unwrap_or(false)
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
    fn code_that_composer_did_not_install_protects_the_vendor_directory() {
        let project = tempfile::tempdir().unwrap();
        let parent = project.path().canonicalize().unwrap();
        let output = parent.join("lib");
        let write = |name: &str, text: &str| {
            let path = parent.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("composer.json", r#"{"config":{"vendor-dir":"lib"}}"#);
        write("composer.lock", "{}");
        write(
            "lib/composer/installed.json",
            r#"{"packages":[{"name":"Monolog/monolog"}]}"#,
        );
        write("lib/autoload.php", "");
        write("lib/monolog/monolog/src/Logger.php", "");
        let protection = || {
            let found = recognize(&output, &parent).unwrap().unwrap();
            found.rule.protection
        };
        assert_eq!(protection(), None);
        for own in [
            "lib/Invoice/Rate.php",
            "lib/monolog/fork/a.php",
            "lib/helpers.php",
        ] {
            write(own, "");
            assert_eq!(protection(), Some(Protection::UnexpectedEntry), "{own}");
            let own = parent.join(own);
            match own.parent().unwrap() {
                dir if dir == output => fs::remove_file(own).unwrap(),
                dir => fs::remove_dir_all(dir).unwrap(),
            }
        }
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
