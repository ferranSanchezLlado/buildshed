//! What package managers and web frameworks leave in a project.
use crate::common::{candidates, clean, run_ok, write};
use std::{fs, path::Path};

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
