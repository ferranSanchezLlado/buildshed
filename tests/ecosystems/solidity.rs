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

#[test]
fn foundry_outputs_go_but_not_deployments_or_failed_inputs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for out in ["out", "deployed"] {
        write(&root.join(out).join("build-info/a.json"), r#"{"id":"a"}"#);
        write(&root.join(out).join("A.sol/A.json"), r#"{"abi":[]}"#);
        write(
            &root.join(out).join("B.yul/B.json"),
            r#"{"abi":null,"id":1}"#,
        );
    }
    for cache in ["cache", "cache_forge"] {
        write(
            &root.join(cache).join("solidity-files-cache.json"),
            r#"{"_format":"","paths":{"artifacts":"out"}}"#,
        );
    }
    write(&root.join("broadcast/A.s.sol/1/run-latest.json"), "{}");
    assert!(candidates(root).is_empty());
    let config = root.join("foundry.toml");
    write(&config, "[profile.default]\nsrc = 'contracts'\n");
    let foreign = [
        "out/deployed.json",
        "cache/fuzz/failures",
        "cache/A.s.sol/1/run-latest.json",
    ];
    check(root, &["cache", "out"], &foreign);
    write(&config, "[profile.default]\ncache_path = './cache_forge'\n");
    check(root, &["cache_forge", "out"], &[]);
}
