# Web library and tool coverage

## Ranked cohorts

These are the first ten results in each source's order, collected with `curl` on **2026-12-01 UTC**. The linked endpoints are live, so ranks and counts can change after the snapshot. The cohorts include infrastructure libraries, frameworks and tools when the source includes them. None of the sources measures unique users or actual project adoption. GitHub stars favor visible and older repositories; downloads include dependency installs, repeat installs and CI. Counts from different registries are not comparable.

**Dependency rule** below means an existing package-manager tree can qualify if the project's package-manager markers match; no individual library is identified for deletion. **Keep** means there is no dedicated removal rule. Large files can still appear in the existing size-based `REVIEW` output.

### JavaScript — GitHub stars

[GitHub Search API query](https://api.github.com/search/repositories?q=language%3AJavaScript+topic%3Alibrary+fork%3Afalse+archived%3Afalse&sort=stars&order=desc&per_page=10): `language:JavaScript topic:library fork:false archived:false`, `sort=stars`, `order=desc`, `per_page=10`. Uses GitHub's primary-language classification and repository-owner topic tags; it misses untagged and cross-language libraries. `incomplete_results` was `false`.

| Rank | Repository | Stars | Artifact disposition |
|---:|---|---:|---|
| 1 | [react/react](https://github.com/react/react) | 252,998 | Dependency rule; keep application source and bundles. |
| 2 | [framework7io/framework7](https://github.com/framework7io/framework7) | 18,786 | Dependency rule; keep app builds and copied framework assets. |
| 3 | [klaudiosinani/signale](https://github.com/klaudiosinani/signale) | 9,169 | Dependency rule; keep application logs. |
| 4 | [sbstjn/timesheet.js](https://github.com/sbstjn/timesheet.js) | 6,966 | Dependency rule; keep copied scripts and timesheet data. |
| 5 | [needim/noty](https://github.com/needim/noty) | 6,615 | Dependency rule; keep copied notification scripts, styles and assets. |
| 6 | [angus-c/just](https://github.com/angus-c/just) | 6,187 | Dependency rule; keep copied utility modules. |
| 7 | [stdlib-js/stdlib](https://github.com/stdlib-js/stdlib) | 6,041 | Dependency rule; keep custom builds and numerical datasets outside it. |
| 8 | [mpetroff/pannellum](https://github.com/mpetroff/pannellum) | 4,932 | Dependency rule; keep panoramas, tiles and deployment output. |
| 9 | [imbrn/v8n](https://github.com/imbrn/v8n) | 4,140 | Dependency rule; keep validation definitions and fixtures. |
| 10 | [tholman/cursor-effects](https://github.com/tholman/cursor-effects) | 4,105 | Dependency rule; keep copied scripts and custom effects. |

### TypeScript — GitHub stars

[GitHub Search API query](https://api.github.com/search/repositories?q=language%3ATypeScript+topic%3Alibrary+fork%3Afalse+archived%3Afalse&sort=stars&order=desc&per_page=10): `language:TypeScript topic:library fork:false archived:false`, `sort=stars`, `order=desc`, `per_page=10`. The JavaScript cohort's language and topic limits also apply here. `incomplete_results` was `false`.

| Rank | Repository | Stars | Artifact disposition |
|---:|---|---:|---|
| 1 | [heroui-inc/heroui](https://github.com/heroui-inc/heroui) | 31,342 | Dependency rule; keep application styles, themes and components. |
| 2 | [anomalyco/opentui](https://github.com/anomalyco/opentui) | 13,967 | Dependency rule; keep terminal application builds outside it. |
| 3 | [barbajs/barba](https://github.com/barbajs/barba) | 13,013 | Dependency rule; keep static sites and transition assets. |
| 4 | [margelo/react-native-vision-camera](https://github.com/margelo/react-native-vision-camera) | 9,668 | Dependency rule; keep recordings and application native builds. |
| 5 | [Hopding/pdf-lib](https://github.com/Hopding/pdf-lib) | 8,706 | Dependency rule; keep input and output PDFs. |
| 6 | [Vanilagy/mediabunny](https://github.com/Vanilagy/mediabunny) | 7,577 | Dependency rule; keep media inputs, exports and fixtures. |
| 7 | [ibelick/motion-primitives](https://github.com/ibelick/motion-primitives) | 7,077 | Keep copied or generated component source. |
| 8 | [chakra-ui/zag](https://github.com/chakra-ui/zag) | 5,295 | Dependency rule; keep state-machine source and generated components. |
| 9 | [KingSora/OverlayScrollbars](https://github.com/KingSora/OverlayScrollbars) | 5,251 | Dependency rule; keep copied assets and customized stylesheets. |
| 10 | [rolldown/tsdown](https://github.com/rolldown/tsdown) | 4,355 | Dependency rule; keep `dist`, generated declarations and source maps. |

### CSS — GitHub stars

[GitHub Search API query](https://api.github.com/search/repositories?q=topic%3Acss-framework+fork%3Afalse+archived%3Afalse&sort=stars&order=desc&per_page=10): `topic:css-framework fork:false archived:false`, `sort=stars`, `order=desc`, `per_page=10`. This is a framework-and-related-library proxy. There is no primary-language filter: CSS libraries can be classified as JavaScript, TypeScript, Sass or HTML. Untagged libraries and CSS tools outside the topic are missed. `incomplete_results` was `false`.

| Rank | Repository | Stars | Artifact disposition |
|---:|---|---:|---|
| 1 | [twbs/bootstrap](https://github.com/twbs/bootstrap) | 175,124 | Dependency rule; keep customized and copied CSS and JS. |
| 2 | [tailwindlabs/tailwindcss](https://github.com/tailwindlabs/tailwindcss) | 99,020 | Dependency rule; keep emitted CSS and custom themes. |
| 3 | [Semantic-Org/Semantic-UI](https://github.com/Semantic-Org/Semantic-UI) | 50,988 | Dependency rule; keep customized theme trees and frontend distributions. |
| 4 | [jgthms/bulma](https://github.com/jgthms/bulma) | 50,026 | Dependency rule; keep CSS vendored or customized outside it. |
| 5 | [saadeghi/daisyui](https://github.com/saadeghi/daisyui) | 43,057 | Dependency rule; keep custom themes and compiled CSS. |
| 6 | [Dogfalo/materialize](https://github.com/Dogfalo/materialize) | 38,763 | Dependency rule; keep copied framework assets and application styles. |
| 7 | [nostalgic-css/NES.css](https://github.com/nostalgic-css/NES.css) | 21,871 | Dependency rule; keep copied styles and static assets. |
| 8 | [thomaspark/bootswatch](https://github.com/thomaspark/bootswatch) | 14,751 | Dependency rule; keep downloaded and edited themes. |
| 9 | [wenzhixin/bootstrap-table](https://github.com/wenzhixin/bootstrap-table) | 11,807 | Dependency rule; keep copied table scripts, styles and data. |
| 10 | [picturepan2/spectre](https://github.com/picturepan2/spectre) | 11,301 | Dependency rule; keep compiled and customized styles. |

### PHP — Packagist trending rank

First ten `packages` in [Packagist's `/explore/popular.json`](https://packagist.org/explore/popular.json), default first page. The [endpoint ranks by `downloads:trending`](https://github.com/composer/packagist/blob/main/src/Controller/ExploreController.php); it does not return the ranking score. The accompanying `downloads` field is shown for context and does not determine the order in this table. Transitive packages, polyfills and interfaces are included.

| Rank | Package | Reported downloads | Artifact disposition |
|---:|---|---:|---|
| 1 | [symfony/deprecation-contracts](https://packagist.org/packages/symfony/deprecation-contracts) | 1,036,949,781 | Dependency rule; keep deprecation logs. |
| 2 | [symfony/polyfill-mbstring](https://packagist.org/packages/symfony/polyfill-mbstring) | 1,373,413,262 | Dependency rule; no dedicated outputs. |
| 3 | [symfony/console](https://packagist.org/packages/symfony/console) | 1,289,285,870 | Dependency rule; keep command outputs and framework-level `var/`. |
| 4 | [psr/log](https://packagist.org/packages/psr/log) | 1,370,343,193 | Dependency rule; keep application and audit logs. |
| 5 | [guzzlehttp/psr7](https://packagist.org/packages/guzzlehttp/psr7) | 1,216,675,351 | Dependency rule; keep message fixtures and streams saved by applications. |
| 6 | [psr/http-message](https://packagist.org/packages/psr/http-message) | 1,226,745,616 | Dependency rule; keep message fixtures and recorded responses. |
| 7 | [symfony/string](https://packagist.org/packages/symfony/string) | 915,848,342 | Dependency rule; no dedicated outputs. |
| 8 | [psr/container](https://packagist.org/packages/psr/container) | 1,202,480,059 | Dependency rule; keep application container source and configured artifacts. |
| 9 | [symfony/service-contracts](https://packagist.org/packages/symfony/service-contracts) | 1,056,000,895 | Dependency rule; keep application service definitions. |
| 10 | [symfony/polyfill-intl-normalizer](https://packagist.org/packages/symfony/polyfill-intl-normalizer) | 1,026,124,481 | Dependency rule; no dedicated outputs. |

### Ruby — RubyGems all-time downloads

First page of [RubyGems Stats](https://rubygems.org/stats), “All Time Most Downloaded,” ranks 1–10 of the 100 displayed. Totals count all versions, give long-lived gems more time to accumulate downloads, and include tools such as Bundler and Rake.

| Rank | Gem | Downloads | Artifact disposition |
|---:|---|---:|---|
| 1 | [bundler](https://rubygems.org/gems/bundler) | 4,013,854,796 | Dependency rule for verified `vendor/bundle`; keep lockfiles, `.bundle/config` and packaged `vendor/cache`. |
| 2 | [aws-sdk-core](https://rubygems.org/gems/aws-sdk-core) | 1,805,687,757 | Dependency rule; keep local config, logs and downloaded application data. |
| 3 | [aws-sigv4](https://rubygems.org/gems/aws-sigv4) | 1,601,500,632 | Dependency rule; keep request fixtures and signing configuration. |
| 4 | [aws-partitions](https://rubygems.org/gems/aws-partitions) | 1,571,124,507 | Dependency rule; keep project-local endpoint data. |
| 5 | [i18n](https://rubygems.org/gems/i18n) | 1,494,656,944 | Dependency rule; keep translation files. |
| 6 | [activesupport](https://rubygems.org/gems/activesupport) | 1,493,101,293 | Dependency rule; keep application-managed cache and state. |
| 7 | [rake](https://rubygems.org/gems/rake) | 1,479,870,674 | Dependency rule; keep task output paths without a separate signature. |
| 8 | [jmespath](https://rubygems.org/gems/jmespath) | 1,477,645,327 | Dependency rule; keep input data and query results. |
| 9 | [json](https://rubygems.org/gems/json) | 1,451,924,664 | Dependency rule for native extensions inside the verified Bundler tree; keep application JSON data. |
| 10 | [concurrent-ruby](https://rubygems.org/gems/concurrent-ruby) | 1,437,345,268 | Dependency rule; no dedicated outputs. |

### Dart — pub.dev popularity rank

First page of [pub.dev `/api/search?sort=popularity`](https://pub.dev/api/search?sort=popularity) with no text query. The endpoint returns the registry's order without numerical rank scores. `downloadCount30Days` from [`/api/packages/<package>/score`](https://pub.dev/api/packages/http/score) is a separate rolling measurement, shown for context. The cohort includes publicly indexed Dart and Flutter packages; SDK components and private packages are outside it.

| Rank | Package | 30-day downloads | Artifact disposition |
|---:|---|---:|---|
| 1 | [http](https://pub.dev/packages/http) | 15,272,934 | Keep HTTP fixtures and app files. |
| 2 | [intl](https://pub.dev/packages/intl) | 14,222,747 | Keep translation catalogs and generated localization Dart sources. |
| 3 | [uuid](https://pub.dev/packages/uuid) | 19,522,985 | Keep identifiers, fixtures and application data. |
| 4 | [path_provider](https://pub.dev/packages/path_provider) | 11,155,400 | Keep application documents and support files in resolved directories. |
| 5 | [url_launcher](https://pub.dev/packages/url_launcher) | 10,220,894 | Keep application and platform configuration. |
| 6 | [shared_preferences](https://pub.dev/packages/shared_preferences) | 9,671,445 | Keep preference data and test fixtures. |
| 7 | [crypto](https://pub.dev/packages/crypto) | 22,144,891 | Keep checksums, test vectors and application files. |
| 8 | [image_picker](https://pub.dev/packages/image_picker) | 6,386,086 | Keep picked and captured media, including copies in app cache paths. |
| 9 | [flutter_svg](https://pub.dev/packages/flutter_svg) | 6,940,240 | Keep SVG sources and converted assets outside identified build caches. |
| 10 | [dio](https://pub.dev/packages/dio) | 5,484,883 | Keep downloaded files and app-configured network caches. |

## Additional artifact recognizers

The following tools provide concrete cache layouts beyond the ranked cohorts. Each new match uses `Match::build`, preserving the scanner's checks for nested project manifests. Marker files must be regular files; directory and intermediate path markers must not be symlinks. Git tracked/ignore checks and filesystem boundaries still apply. The signatures intentionally skip alternate layouts, manual output locations and versions without the relevant fingerprints.

| Candidate | Required project and output markers | Scope and upstream evidence |
|---|---|---|
| `.parcel-cache` | Adjacent `package.json` and `.parcelrc`; cache contains `data.mdb` and `lock.mdb`. | Shared JS and CSS cache. Keep `dist`, CSS and source maps. [Parcel default options](https://github.com/parcel-bundler/parcel/blob/v2/packages/core/core/src/resolveOptions.js), [LMDB cache implementation](https://github.com/parcel-bundler/parcel/blob/v2/packages/core/cache/src/LMDBCache.js), [LMDB directory filenames](https://github.com/LMDB/lmdb/blob/mdb.master/libraries/liblmdb/mdb.c). |
| `.next/cache/webpack` | Project `package.json`, one of `next.config.js`, `.mjs`, or `.ts`, `.next/BUILD_ID`, and cache `client-production/index.pack`. | Keep the rest of `.next` and static exports. [Next webpack filesystem cache](https://github.com/vercel/next.js/blob/canary/packages/next/src/build/webpack-config.ts), [build ID constant](https://github.com/vercel/next.js/blob/canary/packages/next/src/shared/lib/constants.ts), [webpack pack cache](https://github.com/webpack/webpack/blob/main/lib/cache/PackFileCacheStrategy.js). |
| `.phpunit.cache` | Adjacent `composer.json` and `phpunit.xml` or `phpunit.xml.dist`; cache contains `test-results`. | Keep legacy result files, JUnit XML and coverage reports outside the cache. [PHPUnit cache configuration and contents](https://docs.phpunit.de/en/12.5/xml-configuration-file.html#the-cachedirectory-attribute). |
| `.jekyll-cache` | Adjacent `Gemfile` and `_config.yml`; cache contains `.gitignore` and the `Jekyll/Cache/Jekyll--Cache` directory. | Keep `_site`, `.jekyll-metadata` and source assets. [Default configuration](https://github.com/jekyll/jekyll/blob/master/lib/jekyll/configuration.rb), [cache setup](https://github.com/jekyll/jekyll/blob/master/lib/jekyll/site.rb), [cache namespace](https://github.com/jekyll/jekyll/blob/master/lib/jekyll/cache.rb). |
| `tmp/cache/bootsnap/compile-cache-iseq` | Project `Gemfile.lock` and `config/boot.rb`; sibling `load-path-cache` file; at least one two-digit lowercase hexadecimal shard directory containing a regular 14-digit lowercase hexadecimal file. | Keep general `tmp`, `storage`, logs and databases. [Bootsnap cache setup](https://github.com/rails/bootsnap/blob/main/lib/bootsnap.rb), [ISeq cache naming](https://github.com/rails/bootsnap/blob/main/lib/bootsnap/compile_cache/iseq.rb), [native shard naming](https://github.com/rails/bootsnap/blob/main/ext/bootsnap/bootsnap.c). |
| `.dart_tool/build` | Project `pubspec.yaml`; cache contains `asset_graph.json` and `entrypoint/build.dart`. | Fallback when the existing `.dart_tool` rule does not already match. Keep generated source alongside application code and declared output trees. [build_runner path constants](https://github.com/dart-lang/build/blob/master/build_runner/lib/src/constants.dart), [build_runner internal files](https://pub.dev/packages/build_runner#internal-files). |
| `build/test_cache` | Project `pubspec.yaml` and `.dart_tool/package_config.json`; cache has `build/<32 lowercase hex>.cache.dill` or `.cache.dill.track.dill`. | Flutter SDK test compiler only; keep general `build`, coverage output and device-test assets. [Flutter test cache path](https://github.com/flutter/flutter/blob/master/packages/flutter_tools/lib/src/test/test_compiler.dart), [kernel cache naming](https://github.com/flutter/flutter/blob/master/packages/flutter_tools/lib/src/bundle.dart). |

The scanner reports `.eslintcache`, `.stylelintcache`, and `*.tsbuildinfo` as `REVIEW` beside `package.json` or `tsconfig.json`, and `.phpunit.result.cache` beside `composer.json`, even below the size threshold. These filename predicates do not participate in removal matching.
