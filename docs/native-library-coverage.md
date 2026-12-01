# Native library coverage: GitHub search proxy

## Method and limitations

Snapshot queried 2026-12-01 with GitHub REST repository search, sorted by
`stargazers_count` descending (`order=desc`, `per_page=10`). Exact query form:

`https://api.github.com/search/repositories?q=language%3A$LANG%20topic%3Alibrary%20fork%3Afalse%20archived%3Afalse&sort=stars&order=desc&per_page=10`

Language values were percent-encoded: Java, Kotlin, Scala, C, `C%2B%2B`,
Objective-C, Swift. Results below report the repository's **star count at
retrieval**, not package downloads, installations, or a universal measure of
library popularity. This is a reproducible repository-level proxy, not a
validated package-level ranking: GitHub topic tagging and language detection
omit or misclassify libraries, and repositories may be apps, collections,
mirrors, or deprecated. No silent substitution or hand-curated replacements.
The exact search filters were retained for every language; no broader query
results are mixed into these tables.

## Disposition policy

The rows are evidence of popular library repositories, **not cleanup targets**.
Protect library source, dependencies, checkouts, package caches, vendored code,
generated source, and application/user data. Only project-local generated build
outputs with recognized project descriptors and output-marker evidence are
candidates. A familiar directory name alone is not sufficient. Maven/Gradle/SBT
outputs retain nested-project protection. CMake requires `CMakeLists.txt` and
either `CMakeCache.txt`, or both `cmake_install.cmake` and
`CMakeFiles/cmake.check_cache` / `CMakeFiles/TargetDirectories.txt`; `Makefile`
or `build.ninja` alone does not qualify. SwiftPM's legacy `build.db` signature
retains cache behavior; `workspace-state.json` requires `debug.yaml` and is
protected against nested projects. These rules describe project outputs, not
the libraries listed below.

## Java

| Rank | Repository (link) | Stars | Cleanup disposition |
|---:|---|---:|---|
| 1 | [roughike/BottomBar](https://github.com/roughike/BottomBar) | 8,339 | Protect source/dependencies; only evidenced project build output eligible |
| 2 | [nayuki/QR-Code-generator](https://github.com/nayuki/QR-Code-generator) | 6,850 | Same |
| 3 | [Devlight/InfiniteCycleViewPager](https://github.com/Devlight/InfiniteCycleViewPager) | 5,671 | Same |
| 4 | [bitcoinj/bitcoinj](https://github.com/bitcoinj/bitcoinj) | 5,238 | Same |
| 5 | [Devlight/NavigationTabBar](https://github.com/Devlight/NavigationTabBar) | 4,912 | Same |
| 6 | [Ramotion/folding-cell-android](https://github.com/Ramotion/folding-cell-android) | 4,871 | Same |
| 7 | [apache/shiro](https://github.com/apache/shiro) | 4,467 | Same |
| 8 | [apache/logging-log4j2](https://github.com/apache/logging-log4j2) | 3,644 | Same |
| 9 | [amitshekhariitbhu/PRDownloader](https://github.com/amitshekhariitbhu/PRDownloader) | 3,392 | Same |
| 10 | [apache/pdfbox](https://github.com/apache/pdfbox) | 3,144 | Same |

## Kotlin

| Rank | Repository (link) | Stars | Cleanup disposition |
|---:|---|---:|---|
| 1 | [InsertKoinIO/koin](https://github.com/InsertKoinIO/koin) | 10,029 | Protect source/dependencies; only evidenced project build output eligible |
| 2 | [androidx/androidx](https://github.com/androidx/androidx) | 6,155 | Same |
| 3 | [ChuckerTeam/chucker](https://github.com/ChuckerTeam/chucker) | 4,593 | Same |
| 4 | [hegaojian/JetpackMvvm](https://github.com/hegaojian/JetpackMvvm) | 3,578 | Same |
| 5 | [skydoves/landscapist](https://github.com/skydoves/landscapist) | 2,588 | Same |
| 6 | [TakuSemba/MultiSnapRecyclerView](https://github.com/TakuSemba/MultiSnapRecyclerView) | 2,487 | Same |
| 7 | [margelo/react-native-blurhash](https://github.com/margelo/react-native-blurhash) | 2,238 | Same |
| 8 | [HighCapable/YukiHook](https://github.com/HighCapable/YukiHook) | 2,229 | Same |
| 9 | [dev-labs-bg/transitioner](https://github.com/dev-labs-bg/transitioner) | 2,043 | Same |
| 10 | [oneHamidreza/MeowBottomNavigation](https://github.com/oneHamidreza/MeowBottomNavigation) | 1,438 | Same |

## Scala

| Rank | Repository (link) | Stars | Cleanup disposition |
|---:|---|---:|---|
| 1 | [plokhotnyuk/jsoniter-scala](https://github.com/plokhotnyuk/jsoniter-scala) | 819 | Protect source/dependencies; only evidenced project build output eligible |
| 2 | [wix-incubator/accord](https://github.com/wix-incubator/accord) | 534 | Same |
| 3 | [vigoo/prox](https://github.com/vigoo/prox) | 97 | Same |
| 4 | [geirolz/advxml](https://github.com/geirolz/advxml) | 63 | Same |
| 5 | [vigoo/desert](https://github.com/vigoo/desert) | 62 | Same |
| 6 | [domino-osgi/domino](https://github.com/domino-osgi/domino) | 54 | Same |
| 7 | [FinochioM/S2D](https://github.com/FinochioM/S2D) | 52 | Same |
| 8 | [jap-company/fields](https://github.com/jap-company/fields) | 49 | Same |
| 9 | [Sqooba/scala-timeseries-lib](https://github.com/Sqooba/scala-timeseries-lib) | 30 | Same |
| 10 | [vigoo/clipp](https://github.com/vigoo/clipp) | 28 | Same |

## C

| Rank | Repository (link) | Stars | Cleanup disposition |
|---:|---|---:|---|
| 1 | [curl/curl](https://github.com/curl/curl) | 43,757 | Protect source/install/data; only evidenced project build output eligible |
| 2 | [FreeRDP/FreeRDP](https://github.com/FreeRDP/FreeRDP) | 14,081 | Same |
| 3 | [libgit2/libgit2](https://github.com/libgit2/libgit2) | 10,662 | Same |
| 4 | [libimobiledevice/libimobiledevice](https://github.com/libimobiledevice/libimobiledevice) | 8,400 | Same |
| 5 | [lpereira/lwan](https://github.com/lpereira/lwan) | 6,048 | Same |
| 6 | [RandyGaul/cute_headers](https://github.com/RandyGaul/cute_headers) | 5,105 | Same |
| 7 | [attractivechaos/klib](https://github.com/attractivechaos/klib) | 4,753 | Same |
| 8 | [unikraft/unikraft](https://github.com/unikraft/unikraft) | 3,953 | Same |
| 9 | [fragglet/c-algorithms](https://github.com/fragglet/c-algorithms) | 3,622 | Same |
| 10 | [bdwgc/bdwgc](https://github.com/bdwgc/bdwgc) | 3,571 | Same |

## C++

| Rank | Repository (link) | Stars | Cleanup disposition |
|---:|---|---:|---|
| 1 | [ocornut/imgui](https://github.com/ocornut/imgui) | 77,316 | Protect source/install/data; only evidenced project build output eligible |
| 2 | [wolfpld/tracy](https://github.com/wolfpld/tracy) | 17,210 | Same |
| 3 | [webview/webview](https://github.com/webview/webview) | 14,350 | Same |
| 4 | [OpenGenus/cosmos](https://github.com/OpenGenus/cosmos) | 13,749 | Same; query result is a collection, not a single library |
| 5 | [apache/thrift](https://github.com/apache/thrift) | 10,973 | Same |
| 6 | [tdlib/td](https://github.com/tdlib/td) | 9,345 | Same |
| 7 | [realsenseai/librealsense](https://github.com/realsenseai/librealsense) | 9,120 | Same |
| 8 | [libcpr/cpr](https://github.com/libcpr/cpr) | 7,489 | Same |
| 9 | [CGAL/cgal](https://github.com/CGAL/cgal) | 6,149 | Same |
| 10 | [arvidn/libtorrent](https://github.com/arvidn/libtorrent) | 6,140 | Same |

## Objective-C

| Rank | Repository (link) | Stars | Cleanup disposition |
|---:|---|---:|---|
| 1 | [WenchaoD/FSCalendar](https://github.com/WenchaoD/FSCalendar) | 10,626 | Protect source/dependencies; only evidenced project build output eligible |
| 2 | [KrauseFx/TSMessages](https://github.com/KrauseFx/TSMessages) | 4,829 | Same |
| 3 | [google/promises](https://github.com/google/promises) | 3,828 | Same |
| 4 | [500px/greedo-layout-for-ios](https://github.com/500px/greedo-layout-for-ios) | 816 | Same |
| 5 | [apache/cordova-plugin-statusbar](https://github.com/apache/cordova-plugin-statusbar) | 617 | Same |
| 6 | [apache/cordova-plugin-network-information](https://github.com/apache/cordova-plugin-network-information) | 464 | Same |
| 7 | [DK1DA/KIImagePager](https://github.com/DK1DA/KIImagePager) | 322 | Same |
| 8 | [saru2020/SARUnArchiveANY](https://github.com/saru2020/SARUnArchiveANY) | 316 | Same |
| 9 | [SunriseOYR/ORCharts](https://github.com/SunriseOYR/ORCharts) | 153 | Same |
| 10 | [chrisledet/CLTableWithFooterViewController](https://github.com/chrisledet/CLTableWithFooterViewController) | 102 | Same |

## Swift

| Rank | Repository (link) | Stars | Cleanup disposition |
|---:|---|---:|---|
| 1 | [Ramotion/animated-tab-bar](https://github.com/Ramotion/animated-tab-bar) | 11,077 | Protect source/dependencies; only evidenced project build output eligible |
| 2 | [Ramotion/folding-cell](https://github.com/Ramotion/folding-cell) | 10,169 | Same |
| 3 | [SwiftUIX/SwiftUIX](https://github.com/SwiftUIX/SwiftUIX) | 8,208 | Same |
| 4 | [Ramotion/expanding-collection](https://github.com/Ramotion/expanding-collection) | 5,510 | Same |
| 5 | [Yummypets/YPImagePicker](https://github.com/Yummypets/YPImagePicker) | 4,482 | Same |
| 6 | [roberthein/BouncyLayout](https://github.com/roberthein/BouncyLayout) | 4,230 | Same |
| 7 | [roberthein/TinyConstraints](https://github.com/roberthein/TinyConstraints) | 4,072 | Same |
| 8 | [Ramotion/swift-ui-animation-components-and-libraries](https://github.com/Ramotion/swift-ui-animation-components-and-libraries) | 3,716 | Same; query result is a collection, not a single library |
| 9 | [willowtreeapps/spruce-ios](https://github.com/willowtreeapps/spruce-ios) | 3,419 | Same |
| 10 | [Ramotion/circle-menu](https://github.com/Ramotion/circle-menu) | 3,400 | Same |

## Review-only filter API

`review_filters` predicates produce review findings only; they must never
create cleanup candidates. If adding native test/profiling report patterns,
keep them narrow and explicitly review-only. Generic names such as `coverage`,
`reports`, `build`, or `out` are not deletion evidence.
