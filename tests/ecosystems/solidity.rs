use crate::common::*;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Every entry of `outputs` is a candidate until `foreign` lies in it.
fn check(root: &Path, outputs: &[&str], foreign: &[&str]) {
    let found = || {
        let mut found = candidates(root);
        found.sort();
        found
    };
    let paths = |outputs: &[&str]| outputs.iter().map(PathBuf::from).collect::<Vec<_>>();
    assert_eq!(found(), paths(outputs));
    for file in foreign {
        write(&root.join(file), "[]");
        let rest: Vec<_> = outputs
            .iter()
            .copied()
            .filter(|output| !Path::new(file).starts_with(output))
            .collect();
        assert_eq!(found(), paths(&rest), "{file}");
        fs::remove_file(root.join(file)).unwrap();
    }
}

#[test]
fn hardhat_outputs_go_unless_a_file_in_them_is_not_its_own() {
    let temp = tempfile::tempdir().unwrap();
    for (version, info, index) in [
        (
            "2",
            r#"{"id":"00d3cd8f1ad0ffb09fe8092cffe92616","_format":"hh-sol-build-info-1"}"#,
            "solidity-files-cache.json",
        ),
        (
            "3",
            "{\n  \"_format\": \"hh3-sol-build-info-1\"\n}",
            "compile-cache.json",
        ),
    ] {
        let root = temp.path().join(version);
        write(&root.join("artifacts/build-info/a.json"), info);
        write(&root.join("artifacts/contracts/A.sol/A.json"), info);
        write(&root.join("artifacts/artifacts.d.ts"), "");
        write(
            &root.join("cache").join(index),
            "{\n  \"_format\": \"hh-sol-cache-2\"",
        );
        // Ignition copies them for each deployment.
        write(
            &root.join("ignition/deployments/chain-1/artifacts/build-info/a.json"),
            info,
        );
        assert!(candidates(&root).is_empty());
        write(&root.join("hardhat.config.ts"), "");
        let foreign = [
            "artifacts/deployed.json",
            "artifacts/contracts/A.sol/addresses.json",
            "cache/console-history.txt",
        ];
        check(&root, &["artifacts", "cache"], &foreign);
    }
}
