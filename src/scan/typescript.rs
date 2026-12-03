//! TypeScript 5 incremental compiler state, verified against a local root source.
use crate::file_io::read_regular;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Component, Path};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildInfo {
    version: String,
    file_names: Vec<String>,
    file_infos: Vec<FileInfo>,
    root: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FileInfo {
    Hash(String),
    Metadata { version: String },
}

pub(super) fn matches(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let Some(config) = read_regular(&path.with_extension("json"), 256 * 1024)
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    else {
        return false;
    };
    let options = &config["compilerOptions"];
    if !(options["incremental"] == true || options["composite"] == true)
        || options.get("tsBuildInfoFile").is_some()
    {
        return false;
    }
    let Some(bytes) = read_regular(path, 8 * 1024 * 1024) else {
        return false;
    };
    let Ok(info) = serde_json::from_slice::<BuildInfo>(&bytes) else {
        return false;
    };
    if !info.version.starts_with("5.") || info.file_names.len() != info.file_infos.len() {
        return false;
    }
    // Root IDs are one-based; tsc may encode a contiguous range as [first,last].
    // Only one matching source is needed. Never open external library paths.
    for root in &info.root {
        let id = root.as_u64().or_else(|| root.as_array()?.first()?.as_u64());
        let Some(index) = id
            .and_then(|id| id.checked_sub(1))
            .and_then(|i| usize::try_from(i).ok())
        else {
            continue;
        };
        let Some(source) = info.file_names.get(index).map(Path::new) else {
            continue;
        };
        if !matches!(
            source.extension().and_then(|e| e.to_str()),
            Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx")
        ) || !source
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
            || !crate::rules::regular_relative(parent, source)
        {
            continue;
        }
        let hash = match &info.file_infos[index] {
            FileInfo::Hash(hash) | FileInfo::Metadata { version: hash } => hash,
        };
        if let Some(bytes) = read_regular(&parent.join(source), 4 * 1024 * 1024) {
            // Stale roots are kept for manual review.
            return *hash == format!("{:x}", Sha256::digest(&bytes));
        }
    }
    false
}
