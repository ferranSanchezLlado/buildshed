//! TypeScript 5 incremental state (`.tsbuildinfo`) where the owning
//! `tsconfig.json` puts it, still matching the hash of a local root source.
use crate::{
    fs::read_regular,
    fs::{EntryKind, EntryMetadata},
};
use serde::{Deserialize, Deserializer, de::IgnoredAny};
use sha2::{Digest, Sha256};
use std::{
    io::ErrorKind,
    path::{Component, Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    #[serde(default)]
    compiler_options: CompilerOptions,
    #[serde(default, deserialize_with = "present")]
    extends: bool,
    // Require a JSON object; the derived parser also rejects duplicate known fields.
    #[serde(flatten)]
    _other: IgnoredAny,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompilerOptions {
    #[serde(default, deserialize_with = "some")]
    incremental: Option<bool>,
    #[serde(default)]
    composite: bool,
    #[serde(default, deserialize_with = "some")]
    ts_build_info_file: Option<String>,
    #[serde(default, deserialize_with = "some")]
    out_dir: Option<String>,
    #[serde(default, deserialize_with = "some")]
    out_file: Option<String>,
    #[serde(default, deserialize_with = "some")]
    root_dir: Option<String>,
    #[serde(flatten)]
    _other: IgnoredAny,
}

/// Records that a field was written, whatever its value.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    IgnoredAny::deserialize(deserializer).map(|_| true)
}

// Omission is allowed; an explicitly written option must have its declared type.
fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildInfo {
    version: String,
    file_names: Vec<String>,
    file_infos: Vec<FileInfo>,
    root: Vec<Root>,
    #[serde(default)]
    options: CompilerOptions,
}

/// A one-based index, or inclusive range, into `file_names`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Root {
    Id(usize),
    Range([usize; 2]),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FileInfo {
    Hash(String),
    Metadata { version: String },
}

/// Where a config puts its build info.
enum Layout {
    /// Beside the config, as `NAME.tsbuildinfo`.
    AdjacentDefault,
    /// At `compilerOptions.tsBuildInfoFile`.
    Explicit,
}

/// What a config says about a candidate build-info file.
enum Claim {
    Absent,
    OtherTarget,
    Target(Layout),
}

/// Reads `config`; `None` means it exists but cannot be trusted.
fn config_claim(config: &Path, candidate: &Path) -> Option<Claim> {
    let project = config.parent()?;
    let parent = EntryMetadata::read(project).ok()?;
    match EntryMetadata::read_child(config, &parent, EntryKind::is_file) {
        Ok(Some(_)) => (),
        Err(error) if error.kind() == ErrorKind::NotFound => return Some(Claim::Absent),
        _ => return None,
    }

    let config_json: Config = serde_json::from_slice(&read_regular(config, 256 * 1024)?).ok()?;
    if config_json.extends {
        return None;
    }
    let options = config_json.compiler_options;
    let (target, layout) = if let Some(literal) = options.ts_build_info_file {
        let relative = literal_path(&literal)?;
        if !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        {
            return None;
        }
        (project.join(relative), Layout::Explicit)
    } else {
        if redirects_default(&options) {
            return None;
        }
        (
            config.with_extension("tsbuildinfo"),
            Layout::AdjacentDefault,
        )
    };
    Some(
        if options.incremental.unwrap_or(options.composite) && target == candidate {
            Claim::Target(layout)
        } else {
            Claim::OtherTarget
        },
    )
}

/// These options move the default build-info location away from the config.
fn redirects_default(options: &CompilerOptions) -> bool {
    options.out_dir.is_some() || options.out_file.is_some() || options.root_dir.is_some()
}

/// Finds the single config in scope that claims `candidate`: a same-named
/// `NAME.json` beside it, or the nearest `tsconfig.json`, but not both.
fn owning_project<'a>(candidate: &'a Path, scope: &Path) -> Option<(&'a Path, Layout)> {
    let parent = candidate.parent()?;
    parent.strip_prefix(scope).ok()?;
    let adjacent = candidate.with_extension("json");
    let named = if adjacent.file_name()? != "tsconfig.json"
        && let Claim::Target(layout) = config_claim(&adjacent, candidate)?
    {
        Some((parent, layout))
    } else {
        None
    };

    for project in crate::rules::ancestors_in_scope(parent, scope) {
        // A present config shadows all more distant ones even if it cannot claim this output.
        match config_claim(&project.join("tsconfig.json"), candidate)? {
            Claim::Absent => continue,
            Claim::OtherTarget => break,
            Claim::Target(layout) => return named.is_none().then_some((project, layout)),
        }
    }
    named
}

fn literal_path(value: &str) -> Option<&Path> {
    // Accept only forward-slash literals, with no template syntax or
    // platform-dependent roots (drive, UNC, URL).
    let leaf = value.rsplit('/').next()?;
    if value.contains(['\\', ':', '\0'])
        || value.starts_with('/')
        || value.contains("${")
        || matches!(leaf, "" | "." | "..")
        || cfg!(windows)
            && value
                .split('/')
                .any(|part| !matches!(part, "." | "..") && part.ends_with(['.', ' ']))
    {
        return None;
    }
    Some(Path::new(value))
}

/// Resolves a recorded source name to a regular file inside `project`,
/// without crossing a link or filesystem boundary.
fn local_source(project: &Path, info_dir: &Path, source: &str) -> Option<PathBuf> {
    let source = literal_path(source)?;
    if !matches!(
        source.extension().and_then(|e| e.to_str()),
        Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx")
    ) {
        return None;
    }

    // tsc writes normalized paths relative to the build-info directory.
    // Only leading parents are needed; never collapse a possible symlink detour.
    let mut relative = info_dir.strip_prefix(project).ok()?.to_owned();
    let mut parts = source.components().peekable();
    parts.next_if_eq(&Component::CurDir);
    while parts.next_if_eq(&Component::ParentDir).is_some() {
        if !relative.pop() {
            return None;
        }
    }
    for part in parts {
        let Component::Normal(name) = part else {
            return None;
        };
        relative.push(name);
    }

    let mut path = project.to_owned();
    let mut parent = EntryMetadata::read(project).ok()?;
    let mut parts = relative.iter().peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let expected = if parts.peek().is_some() {
            EntryKind::is_dir
        } else {
            EntryKind::is_file
        };
        parent = EntryMetadata::read_child(&path, &parent, expected).ok()??;
    }
    Some(path)
}

/// Matches build info its owning config claims, recorded consistently by TypeScript 5,
/// whose first readable local root source still has the recorded hash.
pub(super) fn matches(path: &Path, scope: &Path) -> bool {
    let Some((project, layout)) = owning_project(path, scope) else {
        return false;
    };
    let Some(parent) = path.parent() else {
        return false;
    };
    let Some(bytes) = read_regular(path, 8 * 1024 * 1024) else {
        return false;
    };
    // Require a JSON object; serde also accepts a positional array for a struct.
    // Avoid flattening unknown build-info fields, which can be large.
    if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return false;
    }
    let Ok(info) = serde_json::from_slice::<BuildInfo>(&bytes) else {
        return false;
    };
    let type_script_5 = info
        .version
        .strip_prefix("5.")
        .and_then(|version| version.split_once('.'))
        .is_some_and(|(minor, patch)| {
            [minor, patch]
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        });
    if !type_script_5 || info.file_names.len() != info.file_infos.len() {
        return false;
    }
    let consistent_options = match layout {
        Layout::AdjacentDefault => {
            info.options.ts_build_info_file.is_none() && !redirects_default(&info.options)
        }
        Layout::Explicit => info
            .options
            .ts_build_info_file
            .as_deref()
            .and_then(literal_path)
            .is_some_and(|recorded| parent.join(recorded) == path),
    };
    if !consistent_options {
        return false;
    }
    // Validate every one-based ID/range, but use at most the first readable
    // local root and never expand ranges to read additional sources.
    let mut matching_source = None;
    for root in info.root {
        let (first, last) = match root {
            Root::Id(id) => (id, id),
            Root::Range([first, last]) => (first, last),
        };
        if first == 0 || first > last || last > info.file_names.len() {
            return false;
        }
        if matching_source.is_some() {
            continue;
        }
        let index = first - 1;
        let Some(source) = local_source(project, parent, &info.file_names[index]) else {
            continue;
        };
        let hash = match &info.file_infos[index] {
            FileInfo::Hash(hash) | FileInfo::Metadata { version: hash } => hash,
        };
        if let Some(bytes) = read_regular(&source, 4 * 1024 * 1024) {
            // Stale roots are kept for manual review.
            matching_source = Some(*hash == format!("{:x}", Sha256::digest(&bytes)));
        }
    }
    matching_source == Some(true)
}
