use crate::common::{candidates, clean, write};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

const SOURCES: [(&str, &[u8]); 2] = [
    ("a.ts", b"export const a = 1;\n"),
    ("b.ts", b"export const b = 2;\n"),
];

fn preserves(root: &Path, path: &str) {
    assert!(!candidates(root).contains(&PathBuf::from(path)), "{path}");
    clean(root);
    assert!(root.join(path).is_file(), "{path}");
}

fn source_hash(source: &[u8]) -> String {
    format!("{:x}", Sha256::digest(source))
}

/// Minimal 5.9.3-shaped info captured from `tsc`: the two roots use its
/// compressed, one-based `[[first,last]]` encoding and hashes from source text.
fn build_info(root: &Path, candidate: &str, prefix: &str, self_path: Option<&str>) {
    let mut info = json!({
        "version": "5.9.3",
        "fileNames": SOURCES.map(|(name, _)| format!("{prefix}src/{name}")),
        "fileInfos": SOURCES.map(|(_, source)| source_hash(source)),
        "root": [[1, 2]]
    });
    if let Some(self_path) = self_path {
        info["options"] = json!({"tsBuildInfoFile": self_path});
    }
    write(&root.join(candidate), info.to_string());
}

/// Creates the same two-source project for each config/output case.
fn project(root: &Path, config_json: &str, candidate: &str, recorded_path: Option<&str>) {
    for (name, source) in SOURCES {
        write(&root.join(format!("src/{name}")), source);
    }
    write(&root.join("tsconfig.json"), config_json);
    let parents = Path::new(candidate)
        .parent()
        .map_or(0, |parent| parent.components().count());
    let prefix = if parents == 0 {
        "./".to_owned()
    } else {
        "../".repeat(parents)
    };
    build_info(root, candidate, &prefix, recorded_path);
}

fn fixture(config_json: &str, candidate: &str, recorded_path: Option<&str>) -> tempfile::TempDir {
    let tmp = tempdir().unwrap();
    project(tmp.path(), config_json, candidate, recorded_path);
    tmp
}

#[test]
fn configured_nested_build_info_is_removed_without_touching_siblings() {
    let tmp = fixture(
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/state.tsbuildinfo"}}"#,
        "cache/state.tsbuildinfo",
        Some("./state.tsbuildinfo"),
    );
    let root = tmp.path();
    write(&root.join("cache/keep.txt"), b"authored neighboring data");

    assert_eq!(candidates(root), [Path::new("cache/state.tsbuildinfo")]);
    clean(root);
    assert!(!root.join("cache/state.tsbuildinfo").exists());
    assert_eq!(
        fs::read(root.join("cache/keep.txt")).unwrap(),
        b"authored neighboring data"
    );
    assert!(root.join("src/a.ts").is_file());
}

#[test]
fn adjacent_default_is_removed_when_config_and_hash_still_match() {
    let tmp = fixture(
        r#"{"compilerOptions":{"incremental":true}}"#,
        "tsconfig.tsbuildinfo",
        None,
    );
    let root = tmp.path();
    // tsc's plain default-path metadata omits options.tsBuildInfoFile.
    assert_eq!(candidates(root), [Path::new("tsconfig.tsbuildinfo")]);
    let info = root.join("tsconfig.tsbuildinfo");
    let text = fs::read_to_string(&info).unwrap();
    let text = text.replace("5.9.3", "7.1.2");
    write(&info, &text);
    assert!(candidates(root).is_empty(), "SHA-256 in version 7");
    let hashes = SOURCES.map(|(_, source)| source_hash(source));
    let text = hashes
        .iter()
        .fold(text, |text, hash| text.replace(hash, &hash[..32]));
    write(&info, text);
    assert_eq!(candidates(root), [Path::new("tsconfig.tsbuildinfo")]);
    clean(root);
    assert!(!info.exists());
}

#[test]
fn typescript_6_jsonc_and_default_output_layouts_only_remove_matching_metadata() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let cases = [
        (
            "out",
            "dist/tsconfig.tsbuildinfo",
            json!({"outDir":"./"}),
            "",
        ),
        (
            "dot",
            "dist/tsconfig.tsbuildinfo",
            json!({"outDir":"./","rootDir":".."}),
            r#""rootDir":".","#,
        ),
        (
            "src",
            "tsconfig.tsbuildinfo",
            json!({"outDir":"./dist","rootDir":"./src"}),
            r#""rootDir":"src","#,
        ),
    ];
    let mut expected = Vec::new();
    for (name, candidate, recorded, root_dir) in cases {
        let dir = root.join(name);
        let config = format!(
            r#"{{
            // "extends": "ignored",
            "compilerOptions": {{ "incremental": true, /* build */ {root_dir} "outDir": "./dist/", }},
            "include": ["src/**/*.ts",],
        }}"#
        );
        project(&dir, &config, candidate, None);
        let path = dir.join(candidate);
        let mut info: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        info["options"] = recorded;
        info["version"] = json!("6.0.3");
        write(&path, info.to_string());
        write(&dir.join("dist/a.js"), b"keep");
        expected.push(Path::new(name).join(candidate));
    }
    let mut found = candidates(root);
    found.sort();
    expected.sort();
    assert_eq!(found, expected);
    clean(root);
    for path in expected {
        assert!(!root.join(&path).exists());
        let project = root.join(path.components().next().unwrap());
        assert!(project.join("dist/a.js").exists());
        assert!(project.join("src/a.ts").exists());
    }
}

#[test]
fn relocated_info_requires_consistent_directories_and_strict_generated_json() {
    let candidate = "build/tsconfig.tsbuildinfo";
    let tmp = fixture(
        r#"{"compilerOptions":{"incremental":true,"outDir":"build/js","rootDir":"src"}}"#,
        candidate,
        None,
    );
    let root = tmp.path();
    let path = root.join(candidate);
    let mut info: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for options in [
        json!({}),
        json!({"outDir":"./js","rootDir":"../../src"}),
        json!({"outDir":"./other","rootDir":"../src"}),
        json!({"outDir":"./js","rootDir":"../src","tsBuildInfoFile":"./tsconfig.tsbuildinfo"}),
    ] {
        info["options"] = options;
        write(&path, info.to_string());
        assert!(candidates(root).is_empty());
    }
    info["options"] = json!({"outDir":"./js","rootDir":"../src"});
    write(&path, format!("// not generated\n{info}"));
    preserves(root, candidate);
    write(&path, info.to_string());
    assert_eq!(candidates(root), [Path::new(candidate)]);
}

#[test]
fn stale_or_mismatched_build_info_is_preserved() {
    let cases = [
        (
            r#"{"compilerOptions":{"incremental":true,"outDir":"out"}}"#,
            "tsconfig.tsbuildinfo",
            None,
        ),
        (
            r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/active.tsbuildinfo"}}"#,
            "cache/state.tsbuildinfo",
            Some("./state.tsbuildinfo"),
        ),
        (
            r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/state.tsbuildinfo"}}"#,
            "cache/state.tsbuildinfo",
            Some("./tsconfig.tsbuildinfo"),
        ),
    ];
    for (config_json, candidate, recorded_path) in cases {
        let tmp = fixture(config_json, candidate, recorded_path);
        let root = tmp.path();
        preserves(root, candidate);
    }

    let tmp = fixture(
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/state.tsbuildinfo"}}"#,
        "cache/state.tsbuildinfo",
        Some("./state.tsbuildinfo"),
    );
    let root = tmp.path();
    write(&root.join("src/a.ts"), b"changed after compilation\n");
    preserves(root, "cache/state.tsbuildinfo");
}

#[test]
fn invalid_or_ambiguous_configs_do_not_claim_valid_build_info() {
    let cases = [
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/state.tsbuildinfo""#,
        r#"{"extends":"base.json","compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/state.tsbuildinfo"}}"#,
        r#"{"compilerOptions":{"incremental":true,"incremental":true,"tsBuildInfoFile":"cache/state.tsbuildinfo"}}"#,
        r#"{"compilerOptions":{"composite":true,"incremental":false,"tsBuildInfoFile":"cache/state.tsbuildinfo"}}"#,
    ];
    for config_json in cases {
        let tmp = fixture(
            config_json,
            "cache/state.tsbuildinfo",
            Some("./state.tsbuildinfo"),
        );
        let root = tmp.path();
        preserves(root, "cache/state.tsbuildinfo");
    }
}

#[test]
fn nearest_config_shadows_parent_and_missing_scope_config_is_not_inherited() {
    let tmp = fixture(
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"nested/cache/state.tsbuildinfo"}}"#,
        "nested/cache/state.tsbuildinfo",
        Some("./state.tsbuildinfo"),
    );
    let root = tmp.path();
    write(
        &root.join("nested/tsconfig.json"),
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/other.tsbuildinfo"}}"#,
    );
    preserves(root, "nested/cache/state.tsbuildinfo");

    let scope = root.join("nested");
    fs::remove_file(scope.join("tsconfig.json")).unwrap();
    preserves(&scope, "cache/state.tsbuildinfo");
}

#[test]
fn configured_output_cannot_escape_scope_or_use_parent_components() {
    let tmp = tempdir().unwrap();
    let workspace = tmp.path();
    let scope = workspace.join("project");
    fs::create_dir_all(&scope).unwrap();
    for (name, source) in SOURCES {
        write(&scope.join(format!("src/{name}")), source);
    }
    write(
        &scope.join("tsconfig.json"),
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"../outside.tsbuildinfo"}}"#,
    );
    write(&workspace.join("outside.tsbuildinfo"), b"outside output");
    assert!(candidates(&scope).is_empty());
    clean(&scope);
    assert!(workspace.join("outside.tsbuildinfo").is_file());

    // This normalizes to an in-scope file, so keep that actual target present:
    // rejecting `..` must not depend on the target being absent.
    write(
        &scope.join("tsconfig.json"),
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/../outside.tsbuildinfo"}}"#,
    );
    build_info(
        &scope,
        "outside.tsbuildinfo",
        "./",
        Some("./outside.tsbuildinfo"),
    );
    assert!(!candidates(&scope).contains(&PathBuf::from("outside.tsbuildinfo")));
    clean(&scope);
    assert!(scope.join("outside.tsbuildinfo").is_file());
}

#[cfg(unix)]
#[test]
fn symlinked_config_output_parent_and_source_directory_are_not_followed() {
    use std::os::unix::fs::symlink;

    let tmp = fixture(
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/state.tsbuildinfo"}}"#,
        "cache/state.tsbuildinfo",
        Some("./state.tsbuildinfo"),
    );
    let root = tmp.path();
    let external = tempdir().unwrap();
    write(
        &external.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/state.tsbuildinfo"}}"#,
    );
    fs::remove_file(root.join("tsconfig.json")).unwrap();
    symlink(
        external.path().join("tsconfig.json"),
        root.join("tsconfig.json"),
    )
    .unwrap();
    assert!(candidates(root).is_empty());

    fs::remove_file(root.join("tsconfig.json")).unwrap();
    write(
        &root.join("tsconfig.json"),
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/state.tsbuildinfo"}}"#,
    );
    let real_cache = root.join("cache-real");
    fs::rename(root.join("cache"), &real_cache).unwrap();
    symlink(&real_cache, root.join("cache")).unwrap();
    assert!(candidates(root).is_empty());
    clean(root);
    assert!(real_cache.join("state.tsbuildinfo").is_file());

    fs::remove_file(root.join("cache")).unwrap();
    fs::rename(&real_cache, root.join("cache")).unwrap();
    let external_src = external.path().join("src");
    fs::rename(root.join("src"), &external_src).unwrap();
    symlink(&external_src, root.join("src")).unwrap();
    assert!(candidates(root).is_empty());
    clean(root);
    assert!(root.join("cache/state.tsbuildinfo").is_file());
}
