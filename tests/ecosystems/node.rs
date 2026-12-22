//! What package managers and web frameworks leave in a project.
use crate::common::{candidates, run_ok, write};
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
