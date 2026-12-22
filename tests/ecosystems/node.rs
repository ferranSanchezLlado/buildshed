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
