//! Composer dependency installs, PHPUnit result caches and Symfony's cache.
use super::{Context, Match, all, any, file, holds, owner, read_json};
use crate::protection::Protection;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

const MANIFEST_LIMIT: u64 = 256 * 1024;
const INSTALLED_LIMIT: u64 = 16 * 1024 * 1024;

/// What Composer writes into `vendor-dir` besides the packages: its
/// `AutoloadGenerator` and `FilesystemRepository`, in Composer 1 and 2.
const COMPOSER_FILES: &[&str] = &[
    "autoload.php",
    "composer/autoload_classmap.php",
    "composer/autoload_files.php",
    "composer/autoload_namespaces.php",
    "composer/autoload_psr4.php",
    "composer/autoload_real.php",
    "composer/autoload_static.php",
    "composer/ClassLoader.php",
    "composer/include_paths.php",
    "composer/installed.json",
    "composer/installed.php",
    "composer/InstalledVersions.php",
    "composer/LICENSE",
    "composer/platform_check.php",
];

/// What installed packages generate outside their own directory.
const PLUGIN_FILES: &[(&str, &[&str])] = &[
    (
        "automattic/jetpack-autoloader",
        &[
            "autoload_packages.php",
            "jetpack-autoloader",
            "composer/jetpack_autoload_classmap.php",
            "composer/jetpack_autoload_filemap.php",
            "composer/jetpack_autoload_psr4.php",
        ],
    ),
    ("cakephp/plugin-installer", &["cakephp-plugins.php"]),
    ("craftcms/plugin-installer", &["craftcms/plugins.php"]),
    (
        "drupal/core-composer-scaffold",
        &["drupal/DrupalInstalled.php"],
    ),
    ("drupal/core-vendor-hardening", &[".htaccess", "web.config"]),
    ("pestphp/pest-plugin", &["pest-plugins.json"]),
    (
        "php-http/discovery",
        &["composer/GeneratedDiscoveryStrategy.php"],
    ),
    // Without a configuration file, PHPUnit writes beside its own command.
    ("phpunit/phpunit", &["bin/.phpunit.result.cache"]),
    // `simple-phpunit` installs PHPUnit there.
    ("symfony/phpunit-bridge", &["bin/.phpunit"]),
    ("symfony/runtime", &["autoload_runtime.php"]),
    (
        "tbachert/spi",
        &["composer/GeneratedServiceProviderData.php"],
    ),
    (
        "typo3/class-alias-loader",
        &[
            "composer/autoload_classaliasmap.php",
            "composer/autoload_classaliasmap_static.php",
            "typo3/alias-loader-include.php",
        ],
    ),
    (
        "typo3/cms-composer-installers",
        &["typo3/autoload-include.php"],
    ),
    ("typo3/cms-core", &["typo3/PackageArtifact.php"]),
    ("yiisoft/yii2-composer", &["yiisoft/extensions.php"]),
];

const PHPUNIT_CONFIG: &[&str] = &["phpunit.xml", "phpunit.dist.xml", "phpunit.xml.dist"];

/// Matches PHPUnit's result cache directory.
pub(super) fn phpunit(ctx: &Context<'_>) -> Option<Match> {
    (ctx.name == ".phpunit.cache"
        && file(ctx.parent, "composer.json")
        && any(ctx.parent, PHPUNIT_CONFIG)
        && file(ctx.output, "test-results"))
    .then(|| Match::build("rerun the PHPUnit test suite"))
}

const SYMFONY_CACHE: &[&str] = &[
    "CACHEDIR.TAG=Signature: 8a477f597d28d172789f06886806bc55\n\
     # This file is a cache directory tag created by Symfony",
    "*Container.php",
];

/// Matches the cache of one Symfony environment, `var/cache/<env>`. Only Symfony
/// 8.2 and later tag it. Sessions and application pools in it are the user's.
pub(super) fn symfony(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&["var", "cache"])?;
    let stored = |dir: &&str| holds(&ctx.output.join(dir), |_| true, u8::MAX);
    (file(project, "composer.json") && all(ctx.output, SYMFONY_CACHE)).then(|| {
        Match::cache("php bin/console cache:warmup --env=<env>").protected_if(
            ["sessions", "pools/app"].iter().any(stored),
            Protection::UnexpectedEntry,
        )
    })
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
    let expected = project
        .canonicalize()
        .ok()?
        .join(configured_vendor_dir(project)?);
    // Compare literal components under the canonical owner, not a redirected config path.
    (expected == ctx.output.canonicalize().ok()?).then(|| {
        let own_code = !only_installed_packages(ctx.output);
        Match::cache("composer install").protected_if(own_code, Protection::UnexpectedEntry)
    })
}

/// Tests that `vendor` holds nothing but the packages of the install record,
/// their commands, and [`COMPOSER_FILES`] and [`PLUGIN_FILES`]. A project may
/// keep files of its own there, above all when `vendor-dir` is, say, `lib`.
fn only_installed_packages(vendor: &Path) -> bool {
    let record = vendor.join("composer/installed.json");
    let Some(record) = read_json(&record, INSTALLED_LIMIT) else {
        return false;
    };
    let mut expected = HashSet::new();
    let mut expect = |path: &str| {
        expected.insert(path.to_ascii_lowercase());
    };
    COMPOSER_FILES.iter().for_each(|file| expect(file));
    // Composer 1 wrote the bare list.
    let packages = record.get("packages").unwrap_or(&record).as_array();
    for package in packages.into_iter().flatten() {
        let Some(name) = package["name"].as_str() else {
            continue;
        };
        expect(name);
        for command in package["bin"].as_array().into_iter().flatten() {
            let path = command.as_str().unwrap_or_default();
            let link = format!("bin/{}", path.rsplit('/').next().unwrap_or(path));
            expect(&link);
            // Written beside it for Windows.
            expect(&format!("{link}.bat"));
        }
        for (plugin, files) in PLUGIN_FILES {
            if name.eq_ignore_ascii_case(plugin) {
                files.iter().for_each(|file| expect(file));
            }
        }
    }
    let expected = |path: &str| expected.contains(&path.to_ascii_lowercase());
    let names = |dir: &Path| -> std::io::Result<Vec<String>> {
        std::fs::read_dir(dir)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect()
    };
    // Only a directory can be listed, so any other file at the top fails here.
    let known = |top: &String| {
        expected(top)
            || names(&vendor.join(top))
                .is_ok_and(|names| names.iter().all(|name| expected(&format!("{top}/{name}"))))
    };
    names(vendor).is_ok_and(|names| names.iter().all(known))
}

/// Reads `config.vendor-dir` from `composer.json`, defaulting to `vendor`.
fn configured_vendor_dir(project: &Path) -> Option<PathBuf> {
    let value = read_json(&project.join("composer.json"), MANIFEST_LIMIT)?;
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
    fn symfony_cache_needs_its_tag_and_no_application_data() {
        let project = tempfile::tempdir().unwrap();
        let parent = project.path();
        let output = parent.join("var/cache/dev");
        fs::create_dir_all(output.join("pools/app/x")).unwrap();
        fs::write(parent.join("composer.json"), "{}").unwrap();
        fs::write(output.join("App_KernelDevDebugContainer.php"), "").unwrap();
        let found = || recognize(&output, parent).unwrap().map(|found| found.rule);
        let tag = |by: &str| {
            let text = SYMFONY_CACHE[0].split_once('=').unwrap().1;
            fs::write(output.join("CACHEDIR.TAG"), text.replace("Symfony", by)).unwrap();
        };
        tag("hand");
        assert_eq!(found(), None);
        tag("Symfony");
        assert_eq!(found().unwrap().protection, None);
        fs::write(output.join("pools/app/x/data"), "").unwrap();
        let kept = found().unwrap().protection;
        assert_eq!(kept, Some(Protection::UnexpectedEntry));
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
            r#"{"packages":[
                {"name":"Monolog/monolog"},
                {"name":"composer/semver"},
                {"name":"phpunit/phpunit","bin":["bin/PHPUnit"]},
                {"name":"yiisoft/yii2-composer"}
            ]}"#,
        );
        for installed in [
            "autoload.php",
            "bin/.phpunit.result.cache",
            "bin/PHPUnit",
            "bin/PHPUnit.bat",
            "composer/ClassLoader.php",
            "composer/semver/src/Semver.php",
            "monolog/monolog/src/Logger.php",
            "phpunit/phpunit/bin/PHPUnit",
            "yiisoft/extensions.php",
        ] {
            write(&format!("lib/{installed}"), "");
        }
        let protection = || {
            let found = recognize(&output, &parent).unwrap().unwrap();
            found.rule.protection
        };
        assert_eq!(protection(), None);
        for own in [
            "lib/Invoice/Rate.php",
            "lib/monolog/fork/a.php",
            "lib/monolog/Helpers.php",
            "lib/composer/Mine/Own.php",
            "lib/bin/deploy.sh",
            "lib/data.sqlite",
            "lib/.env",
            // Only the Drupal plugin writes it.
            "lib/.htaccess",
        ] {
            let path = parent.join(own);
            let dir = path.parent().unwrap();
            let new_dir = !dir.exists();
            write(own, "");
            assert_eq!(protection(), Some(Protection::UnexpectedEntry), "{own}");
            if new_dir {
                fs::remove_dir_all(dir).unwrap();
            } else {
                fs::remove_file(path).unwrap();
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
