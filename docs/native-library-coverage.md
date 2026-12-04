# Native library coverage: GitHub search proxy

## Snapshot and policy

GitHub REST repository search, queried 2026-12-01; sorted by `stargazers_count`, top 10, filters `language:$LANG topic:library fork:false archived:false` ([query template](https://api.github.com/search/repositories?q=language%3A$LANG%20topic%3Alibrary%20fork%3Afalse%20archived%3Afalse&sort=stars&order=desc&per_page=10)). Languages: Java, Kotlin, Scala, C, C++, Objective-C, Swift. Stars are repository-level proxies, not package installs or validated library rankings: topic/language filters miss or misclassify projects; results may be apps, collections, mirrors, or deprecated. No hand-picked replacements.

These repositories are **not cleanup targets**. Preserve source, dependencies, checkouts, package caches, vendored/generated code and user data. Only project-local output with project descriptor and output markers qualifies. Maven/Gradle/SBT retain nested-project protection. CMake needs `CMakeLists.txt` plus `CMakeCache.txt`, or `cmake_install.cmake` with `CMakeFiles/cmake.check_cache`/`TargetDirectories.txt`; `Makefile`/`build.ninja` alone is insufficient. SwiftPM `build.db` retains cache behavior; `workspace-state.json` requires `debug.yaml` and nested-project protection, or `manifest.pif` plus `out/Intermediates.noindex/XCBuildData/build.db` (Swift Build, cache behavior).

## Java

| # | Repository | Stars |
|---:|---|---:|---|
| 1 | [roughike/BottomBar](https://github.com/roughike/BottomBar) | 8,339 |
| 2 | [nayuki/QR-Code-generator](https://github.com/nayuki/QR-Code-generator) | 6,850 |
| 3 | [Devlight/InfiniteCycleViewPager](https://github.com/Devlight/InfiniteCycleViewPager) | 5,671 |
| 4 | [bitcoinj/bitcoinj](https://github.com/bitcoinj/bitcoinj) | 5,238 |
| 5 | [Devlight/NavigationTabBar](https://github.com/Devlight/NavigationTabBar) | 4,912 |
| 6 | [Ramotion/folding-cell-android](https://github.com/Ramotion/folding-cell-android) | 4,871 |
| 7 | [apache/shiro](https://github.com/apache/shiro) | 4,467 |
| 8 | [apache/logging-log4j2](https://github.com/apache/logging-log4j2) | 3,644 |
| 9 | [amitshekhariitbhu/PRDownloader](https://github.com/amitshekhariitbhu/PRDownloader) | 3,392 |
| 10 | [apache/pdfbox](https://github.com/apache/pdfbox) | 3,144 |

## Kotlin

| # | Repository | Stars |
|---:|---|---:|---|
| 1 | [InsertKoinIO/koin](https://github.com/InsertKoinIO/koin) | 10,029 |
| 2 | [androidx/androidx](https://github.com/androidx/androidx) | 6,155 |
| 3 | [ChuckerTeam/chucker](https://github.com/ChuckerTeam/chucker) | 4,593 |
| 4 | [hegaojian/JetpackMvvm](https://github.com/hegaojian/JetpackMvvm) | 3,578 |
| 5 | [skydoves/landscapist](https://github.com/skydoves/landscapist) | 2,588 |
| 6 | [TakuSemba/MultiSnapRecyclerView](https://github.com/TakuSemba/MultiSnapRecyclerView) | 2,487 |
| 7 | [margelo/react-native-blurhash](https://github.com/margelo/react-native-blurhash) | 2,238 |
| 8 | [HighCapable/YukiHook](https://github.com/HighCapable/YukiHook) | 2,229 |
| 9 | [dev-labs-bg/transitioner](https://github.com/dev-labs-bg/transitioner) | 2,043 |
| 10 | [oneHamidreza/MeowBottomNavigation](https://github.com/oneHamidreza/MeowBottomNavigation) | 1,438 |

## Scala

| # | Repository | Stars |
|---:|---|---:|---|
| 1 | [plokhotnyuk/jsoniter-scala](https://github.com/plokhotnyuk/jsoniter-scala) | 819 |
| 2 | [wix-incubator/accord](https://github.com/wix-incubator/accord) | 534 |
| 3 | [vigoo/prox](https://github.com/vigoo/prox) | 97 |
| 4 | [geirolz/advxml](https://github.com/geirolz/advxml) | 63 |
| 5 | [vigoo/desert](https://github.com/vigoo/desert) | 62 |
| 6 | [domino-osgi/domino](https://github.com/domino-osgi/domino) | 54 |
| 7 | [FinochioM/S2D](https://github.com/FinochioM/S2D) | 52 |
| 8 | [jap-company/fields](https://github.com/jap-company/fields) | 49 |
| 9 | [Sqooba/scala-timeseries-lib](https://github.com/Sqooba/scala-timeseries-lib) | 30 |
| 10 | [vigoo/clipp](https://github.com/vigoo/clipp) | 28 |

## C

| # | Repository | Stars |
|---:|---|---:|---|
| 1 | [curl/curl](https://github.com/curl/curl) | 43,757 |
| 2 | [FreeRDP/FreeRDP](https://github.com/FreeRDP/FreeRDP) | 14,081 |
| 3 | [libgit2/libgit2](https://github.com/libgit2/libgit2) | 10,662 |
| 4 | [libimobiledevice/libimobiledevice](https://github.com/libimobiledevice/libimobiledevice) | 8,400 |
| 5 | [lpereira/lwan](https://github.com/lpereira/lwan) | 6,048 |
| 6 | [RandyGaul/cute_headers](https://github.com/RandyGaul/cute_headers) | 5,105 |
| 7 | [attractivechaos/klib](https://github.com/attractivechaos/klib) | 4,753 |
| 8 | [unikraft/unikraft](https://github.com/unikraft/unikraft) | 3,953 |
| 9 | [fragglet/c-algorithms](https://github.com/fragglet/c-algorithms) | 3,622 |
| 10 | [bdwgc/bdwgc](https://github.com/bdwgc/bdwgc) | 3,571 |

## C++

| # | Repository | Stars |
|---:|---|---:|---|
| 1 | [ocornut/imgui](https://github.com/ocornut/imgui) | 77,316 |
| 2 | [wolfpld/tracy](https://github.com/wolfpld/tracy) | 17,210 |
| 3 | [webview/webview](https://github.com/webview/webview) | 14,350 |
| 4 | [OpenGenus/cosmos](https://github.com/OpenGenus/cosmos) | 13,749 |
| 5 | [apache/thrift](https://github.com/apache/thrift) | 10,973 |
| 6 | [tdlib/td](https://github.com/tdlib/td) | 9,345 |
| 7 | [realsenseai/librealsense](https://github.com/realsenseai/librealsense) | 9,120 |
| 8 | [libcpr/cpr](https://github.com/libcpr/cpr) | 7,489 |
| 9 | [CGAL/cgal](https://github.com/CGAL/cgal) | 6,149 |
| 10 | [arvidn/libtorrent](https://github.com/arvidn/libtorrent) | 6,140 |

## Objective-C

| # | Repository | Stars |
|---:|---|---:|---|
| 1 | [WenchaoD/FSCalendar](https://github.com/WenchaoD/FSCalendar) | 10,626 |
| 2 | [KrauseFx/TSMessages](https://github.com/KrauseFx/TSMessages) | 4,829 |
| 3 | [google/promises](https://github.com/google/promises) | 3,828 |
| 4 | [500px/greedo-layout-for-ios](https://github.com/500px/greedo-layout-for-ios) | 816 |
| 5 | [apache/cordova-plugin-statusbar](https://github.com/apache/cordova-plugin-statusbar) | 617 |
| 6 | [apache/cordova-plugin-network-information](https://github.com/apache/cordova-plugin-network-information) | 464 |
| 7 | [DK1DA/KIImagePager](https://github.com/DK1DA/KIImagePager) | 322 |
| 8 | [saru2020/SARUnArchiveANY](https://github.com/saru2020/SARUnArchiveANY) | 316 |
| 9 | [SunriseOYR/ORCharts](https://github.com/SunriseOYR/ORCharts) | 153 |
| 10 | [chrisledet/CLTableWithFooterViewController](https://github.com/chrisledet/CLTableWithFooterViewController) | 102 |

## Swift

| # | Repository | Stars |
|---:|---|---:|---|
| 1 | [Ramotion/animated-tab-bar](https://github.com/Ramotion/animated-tab-bar) | 11,077 |
| 2 | [Ramotion/folding-cell](https://github.com/Ramotion/folding-cell) | 10,169 |
| 3 | [SwiftUIX/SwiftUIX](https://github.com/SwiftUIX/SwiftUIX) | 8,208 |
| 4 | [Ramotion/expanding-collection](https://github.com/Ramotion/expanding-collection) | 5,510 |
| 5 | [Yummypets/YPImagePicker](https://github.com/Yummypets/YPImagePicker) | 4,482 |
| 6 | [roberthein/BouncyLayout](https://github.com/roberthein/BouncyLayout) | 4,230 |
| 7 | [roberthein/TinyConstraints](https://github.com/roberthein/TinyConstraints) | 4,072 |
| 8 | [Ramotion/swift-ui-animation-components-and-libraries](https://github.com/Ramotion/swift-ui-animation-components-and-libraries) | 3,716 |
| 9 | [willowtreeapps/spruce-ios](https://github.com/willowtreeapps/spruce-ios) | 3,419 |
| 10 | [Ramotion/circle-menu](https://github.com/Ramotion/circle-menu) | 3,400 |

## Review-only filter API

`review_filters` predicates produce review findings only; they must never
create cleanup candidates. If adding native test/profiling report patterns,
keep them narrow and explicitly review-only. Generic names such as `coverage`,
`reports`, `build`, or `out` are not deletion evidence.
