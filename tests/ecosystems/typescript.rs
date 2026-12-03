use std::{fs, path::Path, process::Command};

fn clean(root: &Path) {
    let result = Command::new(env!("CARGO_BIN_EXE_purgo"))
        .arg("clean")
        .arg(root)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn typescript_requires_matching_config_and_local_root_source_hash() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("tsconfig.tsbuildinfo");
    let info = serde_json::json!({
        "version":"5.9.3", "root":[1], "fileNames":["./demo.ts"],
        "fileInfos":["8ddd56a4478052aac936a9d31d6ef165ee3968c394156d6eb2856438c23cb8f1"]
    });
    fs::write(&file, info.to_string()).unwrap();
    fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"incremental":true}}"#,
    )
    .unwrap();
    fs::write(root.join("demo.ts"), "export const answer = 0;").unwrap();
    clean(root);
    assert!(file.is_file());
    fs::write(root.join("demo.ts"), "export const answer = 42;").unwrap();
    clean(root);
    assert!(!file.exists());
    assert!(root.join("demo.ts").is_file());
}
