//! What package managers and web frameworks leave in a project.
use crate::common::{candidates, clean, run_ok, set_modified, write};
use std::{fs, path::Path, time::SystemTime};

#[test]
fn rush_restores_its_temporary_directory_only_where_it_installed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let output = root.join("common/temp");
    for file in [
        "package.json",
        "pnpm-lock.yaml",
        "node_modules/.modules.yaml",
    ] {
        write(&output.join(file), "{}");
    }
    let hint = |hint: &str| run_ok("scan", root, &[]).contains(hint);
    assert!(hint("[pnpm install --frozen-lockfile]"));
    write(&root.join("rush.json"), "{}");
    assert!(hint("[rush install]"));
    let installed_in = |dir: &Path| {
        let flag = serde_json::json!({ "packageManager": "pnpm", "rushJsonFolder": dir });
        write(&output.join("last-install.flag"), flag.to_string());
        candidates(root)
    };
    assert_eq!(installed_in(root), [Path::new("common/temp")]);
    assert!(hint("[rush install]"));
    // Copied from elsewhere.
    let modules = Path::new("common/temp/node_modules");
    assert_eq!(installed_in(&root.join("common")), [modules]);
    fs::create_dir(output.join("node_modules/.pnpm_patches")).unwrap();
    assert!(installed_in(root).is_empty());
}

#[test]
fn yarn_keeps_archives_and_unplugged_packages_that_its_lockfile_does_not_name() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(
        &root.join("yarn.lock"),
        r#"
__metadata:
  version: 8
  cacheKey: 10c0

"@esbuild/linux-arm64@npm:0.25.0":
  version: 0.25.0
  resolution: "@esbuild/linux-arm64@npm:0.25.0"
  conditions: os=linux & cpu=arm64
  languageName: node

"ms@npm:2.1.3":
  version: 2.1.3
  resolution: "ms@npm:2.1.3"
  checksum: 10c0/d924b57e7312b3b63ad21fc5b3dc0af5e78d61a1fc7cfb5457edaf26326bf62b
"#,
    );
    let esbuild = "@esbuild-linux-arm64-npm-0.25.0-5828713729";
    let cache = root.join(".yarn/cache");
    write(&cache.join(".gitignore"), "");
    write(&cache.join("ms-npm-2.1.3-81ff3cfac1-d924b57e73.zip"), "");
    write(&cache.join(format!("{esbuild}-10c0.zip")), "");
    write(&root.join(".yarn/releases/yarn-4.12.0.cjs"), "");
    assert_eq!(candidates(root), [Path::new(".yarn/cache")]);
    for foreign in [
        "ms-npm-2.1.3-81ff3cfac1-aa92de6080.zip",
        "ms-npm-2.1.2-0123456789-d924b57e73.zip",
        "notes.txt",
    ] {
        write(&cache.join(foreign), "");
        assert!(candidates(root).is_empty(), "{foreign}");
        fs::remove_file(cache.join(foreign)).unwrap();
    }

    fs::remove_dir_all(cache).unwrap();
    let unplugged = root.join(".yarn/unplugged");
    write(&unplugged.join(esbuild).join("node_modules/x.js"), "");
    let manifest = root.join("package.json");
    write(&manifest, "{}");
    assert_eq!(candidates(root), [Path::new(".yarn/unplugged")]);
    // `yarn unplug` does this, for people who then edit the package.
    write(
        &manifest,
        r#"{"dependenciesMeta":{"ms@2.1.3":{"unplugged":true}}}"#,
    );
    assert!(candidates(root).is_empty());
    write(&manifest, "{}");
    fs::create_dir(unplugged.join("by-hand")).unwrap();
    assert!(candidates(root).is_empty());
}

#[test]
fn members_of_a_workspace_go_before_the_state_file_that_names_them() {
    let npm =
        r#"{"packages":{"packages/a/node_modules/ms":{},"packages/a/node_modules/@types/ms":{}}}"#;
    let berry = "\"ms@npm:2.1.3\":\n  locations:\n    - \"packages/a/node_modules/ms\"\n    - \"packages/a/node_modules/@types/ms\"\n";
    let classic = r#"{"modulesFolders":["node_modules","packages/a/node_modules"]}"#;
    for (lock, state, text) in [
        ("package-lock.json", ".package-lock.json", npm),
        ("yarn.lock", ".yarn-state.yml", berry),
        ("yarn.lock", ".yarn-integrity", classic),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for file in [
            "package.json",
            lock,
            "packages/a/package.json",
            "packages/a/node_modules/.bin/ms",
            "packages/a/node_modules/ms/index.js",
            "packages/a/node_modules/@types/ms/index.d.ts",
            // No state file names these.
            "packages/b/package.json",
            "packages/b/node_modules/ms/index.js",
        ] {
            write(&root.join(file), text);
        }
        write(&root.join("node_modules").join(state), text);
        let (outer, member) = (
            Path::new("node_modules"),
            Path::new("packages/a/node_modules"),
        );
        assert_eq!(candidates(root), [member, outer], "{state}");
        let by_hand = [".notes", ".pnpm_patches", "mine", "@types/mine"];
        // Yarn Classic does not name the packages.
        let told = if state == ".yarn-integrity" { 2 } else { 4 };
        for by_hand in &by_hand[..told] {
            fs::create_dir(root.join(member).join(by_hand)).unwrap();
            assert_eq!(candidates(root), [outer], "{by_hand}");
            fs::remove_dir(root.join(member).join(by_hand)).unwrap();
        }
        clean(root);
        assert!(!root.join(outer).exists() && !root.join(member).exists());
        assert!(root.join("packages/b/node_modules").exists());
    }
}

#[test]
fn members_of_a_pnpm_workspace_go_if_the_lockfile_or_the_state_names_all_in_them() {
    let lock = "---\nimporters:\n\n  .: {}\n\n---\ncatalogs:\n\n  packages/a:\n    ms:\n\nimporters:\n\n  packages/a:\n    dependencies:\n      '@types/ms':\n        specifier: 1.0.0\n      ms:\n        specifier: 2.1.3\n\n  packages/b:\n    dependencies:\n      other:\n        specifier: 1.0.0\n";
    let yaml = "hoistedLocations:\n  ms@2.1.2:\n    - packages/a/node_modules/real\n";
    let json = r#"{"hoistedLocations": {"ms@2.1.2": ["packages/a/node_modules/real"]}}"#;
    for state in [yaml, json] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for file in [
            "package.json",
            "packages/a/package.json",
            "packages/b/package.json",
        ] {
            write(&root.join(file), "{}");
        }
        write(&root.join("pnpm-lock.yaml"), lock);
        write(&root.join("node_modules/.modules.yaml"), state);
        let (outer, member) = (
            Path::new("node_modules"),
            Path::new("packages/a/node_modules"),
        );
        write(&root.join(member).join("real/index.js"), lock);
        #[cfg(unix)]
        for name in ["ms", "@types/ms"] {
            let link = root.join(member).join(name);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink("nowhere", link).unwrap();
        }
        assert_eq!(candidates(root), [member, outer]);
        // Unknown, of another member, and what pnpm replaces with a link.
        for by_hand in [".ignored_ms", "mine", "other", "@types/node"] {
            write(&root.join(member).join(by_hand).join("a.js"), "");
            assert_eq!(candidates(root), [outer], "{by_hand}");
            fs::remove_dir_all(root.join(member).join(by_hand)).unwrap();
        }
        #[cfg(unix)]
        fs::remove_file(root.join(member).join("ms")).unwrap();
        write(&root.join(member).join("ms/index.js"), "");
        assert_eq!(candidates(root), [outer]);
    }
}

#[test]
fn a_next_export_goes_only_from_where_next_wrote_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let output = root.join("out");
    write(
        &root.join("package.json"),
        r#"{"dependencies":{"next":"16"}}"#,
    );
    for file in [
        "pages/index.js",
        "out/_next/static/Xa81bK/_buildManifest.js",
        ".next/routes-manifest.json",
        ".next/required-server-files.json",
        ".next/server/pages.js",
    ] {
        write(&root.join(file), "");
    }
    write(&root.join(".next/BUILD_ID"), "Xa81bK");
    let exported = |dir: &Path, success: bool| {
        let detail = serde_json::json!({"version": 1, "outDirectory": dir, "success": success});
        write(&root.join(".next/export-detail.json"), detail.to_string());
        candidates(root).contains(&"out".into())
    };
    assert!(!exported(&output, false) && !exported(&root.join("pages"), true));
    fs::rename(output.join("_next"), root.join("_next")).unwrap();
    write(&output.join("index.html"), "another site");
    assert!(!exported(&output, true));
    fs::rename(root.join("_next"), output.join("_next")).unwrap();
    assert!(exported(&output, true));
    clean(root);
    assert!(!output.exists() && !root.join(".next").exists());
}

#[test]
fn installs_without_a_state_file_go_only_if_the_lockfile_names_each_package() {
    // Hoisted by Bun, and npm 6 and older.
    let bun = r#"{"lockfileVersion": 1, "workspaces": {"": {}, "packages/a": {"name": "a"}},
        "packages": {
            "a": ["a@workspace:packages/a"],
            "ms": ["ms@2.1.3", "", {}, "sha512-x"],
            "a/@types/ms": ["@types/ms@0.7.31", "", {}, "sha512-y"],
            "odd": ["is-odd@github:x/is-odd#98e8ff1", {}, "x-is-odd-98e8ff1"],
        },
    }"#;
    let npm = r#"{"lockfileVersion": 1, "dependencies": {
        "a": {"version": "file:packages/a"},
        "ms": {"version": "2.1.3", "resolved": "https://x.org/ms", "integrity": "sha512-x"},
        "odd": {"version": "github:x/is-odd#98e8ff1", "dependencies": {
            "@types/ms": {"version": "0.7.31", "resolved": "https://x.org/t", "integrity": "sha512-y"}}}
    }}"#;
    let package = |name: &str, version: &str, from: &str, hash: &str| {
        serde_json::json!({"name": name, "version": version, "_resolved": from, "_integrity": hash})
            .to_string()
    };
    for (lock, text) in [("bun.lock", bun), ("package-lock.json", npm)] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("package.json"), "{}");
        write(&root.join("packages/a/package.json"), "{}");
        let modules = root.join("node_modules");
        let ms = package("ms", "2.1.3", "https://x.org/ms", "sha512-x");
        let types = package("@types/ms", "0.7.31", "https://x.org/t", "sha512-y");
        write(&modules.join("ms/package.json"), &ms);
        write(
            &modules.join("odd/package.json"),
            package("is-odd", "3.0.1", "github:x/is-odd#98e8ff1", ""),
        );
        write(
            &modules.join("odd/node_modules/@types/ms/package.json"),
            &types,
        );
        write(&modules.join(".bin/ms"), "");
        let found = || candidates(root).contains(&"node_modules".into());
        assert!(!found(), "without {lock}");
        write(&root.join(lock), text);
        assert!(found(), "{lock}");

        for stray in [
            "mine/index.js",
            "odd/node_modules/mine/index.js",
            "notes.txt",
            ".notes",
            ".evalite/index.js",
        ] {
            write(&modules.join(stray), "");
            assert!(!found(), "{lock}: {stray}");
            let top = modules.join(stray.trim_end_matches("/index.js"));
            fs::remove_file(&top)
                .or_else(|_| fs::remove_dir_all(&top))
                .unwrap();
        }
        // A copy to edit, another version, and a package from an archive here.
        write(&modules.join("ms-copy/package.json"), &ms);
        assert!(!found(), "{lock}");
        fs::remove_dir_all(modules.join("ms-copy")).unwrap();
        write(
            &modules.join("ms/package.json"),
            package("ms", "2.1.4", "file:ms.tgz", "sha512-x"),
        );
        write(
            &root.join(lock),
            text.replace("https://x.org/ms", "file:ms.tgz"),
        );
        assert!(!found(), "{lock}");
        write(&root.join(lock), text);
        write(&modules.join("ms/package.json"), &ms);
        #[cfg(unix)]
        for (target, expected) in [("../packages/a", true), ("../packages", false)] {
            std::os::unix::fs::symlink(target, modules.join("a")).unwrap();
            assert_eq!(found(), expected, "{lock}: {target}");
            fs::remove_file(modules.join("a")).unwrap();
        }
    }
    // A member of Bun's workspace, and a project that is none.
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(&root.join("bun.lock"), bun);
    for member in ["packages/a", "packages/b"] {
        write(&root.join(member).join("package.json"), "{}");
        write(
            &root
                .join(member)
                .join("node_modules/@types/ms/package.json"),
            package("@types/ms", "0.7.31", "", ""),
        );
    }
    assert_eq!(candidates(root), [Path::new("packages/a/node_modules")]);
}

#[test]
fn the_cache_of_nx_goes_with_its_index_or_not_at_all() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(
        &root.join(".nx/cache/terminalOutputs/8831157322112809149"),
        "",
    );
    write(&root.join(".nx/workspace-data/machine-v2.db"), "");
    assert!(candidates(root).is_empty());
    write(&root.join("nx.json"), "{}");
    assert_eq!(candidates(root), [Path::new(".nx")]);
    write(&root.join(".nx/nxw.js"), "");
    assert!(candidates(root).is_empty());
}

#[test]
fn an_unpacked_electron_application_goes_but_not_its_installer() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for file in [
        "dist/builder-debug.yml",
        "dist/linux-unpacked/LICENSE.electron.txt",
        "dist/linux-unpacked/resources.pak",
        "dist/linux-unpacked/resources/app/package.json",
        "dist/other-unpacked/resources.pak",
        "dist/app.AppImage",
    ] {
        write(&root.join(file), "{}");
    }
    write(&root.join("package.json"), "{}");
    assert!(candidates(root).is_empty());
    let manifest = r#"{"devDependencies": {"electron-builder": "^26"}}"#;
    write(&root.join("package.json"), manifest);
    assert_eq!(candidates(root), [Path::new("dist/linux-unpacked")]);
    fs::create_dir(root.join("release")).unwrap();
    fs::rename(root.join("dist"), root.join("release/build")).unwrap();
    let nested = Path::new("release/build/linux-unpacked");
    assert_eq!(candidates(root), [nested]);
    fs::rename(root.join("release/build"), root.join("dist")).unwrap();
    // The installer is of an older version, or there is only one for Windows.
    let installer = root.join("dist/app.AppImage");
    set_modified(&installer, SystemTime::UNIX_EPOCH);
    assert!(candidates(root).is_empty());
    fs::remove_file(installer).unwrap();
    write(&root.join("dist/App Setup.exe"), "MZ");
    assert!(candidates(root).is_empty());
}
