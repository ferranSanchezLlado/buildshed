//! TypeScript 5 to 7 incremental state (`.tsbuildinfo`) where the owning
//! `tsconfig.json` puts it, still matching the hash of a local root source. For
//! version 7, whose hash is XXH3, only its form is checked.
use crate::{
    fs::{EntryKind, EntryMetadata, read_regular},
    rules::{lower_hex, read_text},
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
    /// The compiler's default, with the expected directories relative to the project.
    Default {
        out_dir: Option<PathBuf>,
        root_dir: Option<PathBuf>,
    },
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

    // tsconfig is JSONC (comments and trailing commas); generated metadata
    // remains strict JSON. Deserialize directly so duplicate options still fail.
    let text = read_text(config, 256 * 1024)?;
    let config_json: Config =
        serde_json_lenient::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    if config_json.extends {
        return None;
    }
    let options = config_json.compiler_options;
    let (target, layout) = if let Some(literal) = options.ts_build_info_file {
        let relative = resolve(Path::new(""), literal_file(&literal)?)?;
        (project.join(relative), Layout::Explicit)
    } else {
        if options.out_file.is_some() {
            return None;
        }
        let config_dir = |dir: Option<String>| match dir {
            Some(text) => resolve(Path::new(""), literal_path(&text)?).map(Some),
            None => Some(None),
        };
        let out_dir = config_dir(options.out_dir)?;
        let root_dir = config_dir(options.root_dir)?;
        // tsc places the config's name under outDir, preserving the path
        // from rootDir back to the config. Never climb above the project.
        let dir = match (&out_dir, &root_dir) {
            (Some(out), Some(root)) => out.ancestors().nth(root.components().count())?,
            (Some(out), None) => out.as_path(),
            (None, _) => Path::new(""),
        };
        (
            project
                .join(dir)
                .join(config.file_name()?)
                .with_extension("tsbuildinfo"),
            Layout::Default { out_dir, root_dir },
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

/// tsc records directories relative to the build-info file (e.g. `./`
/// for outDir, `../src` for rootDir). Compare without following any links.
fn agrees(expected: Option<&Path>, recorded: Option<&str>, info_dir: &Path) -> bool {
    match (expected, recorded) {
        (None, None) => true,
        (Some(expected), Some(recorded)) => literal_path(recorded)
            .and_then(|path| resolve(info_dir, path))
            .is_some_and(|path| path == expected),
        _ => false,
    }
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

fn literal_file(value: &str) -> Option<&Path> {
    match value.rsplit('/').next()? {
        "" | "." | ".." => None,
        _ => literal_path(value),
    }
}

fn literal_path(value: &str) -> Option<&Path> {
    // Accept only forward-slash literals, with no template syntax or
    // platform-dependent roots (drive, UNC, URL).
    if value.is_empty()
        || value.contains(['\\', ':', '\0'])
        || value.starts_with('/')
        || value.contains("${")
        || cfg!(windows)
            && value
                .split('/')
                .any(|part| !matches!(part, "." | "..") && part.ends_with(['.', ' ']))
    {
        return None;
    }
    Some(Path::new(value))
}

/// Resolve from a project-relative base without escaping it or collapsing
/// symlink detours. Only tsc's leading `..` components can move up.
fn resolve(base: &Path, path: &Path) -> Option<PathBuf> {
    let mut relative = base.to_owned();
    let mut parts = path.components().peekable();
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
    Some(relative)
}

/// Resolves a recorded source name to a regular file inside `project`,
/// without crossing a link or filesystem boundary.
fn local_source(project: &Path, info_dir: &Path, source: &str) -> Option<PathBuf> {
    let source = literal_file(source)?;
    if !matches!(
        source.extension().and_then(|e| e.to_str()),
        Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx")
    ) {
        return None;
    }
    let relative = resolve(info_dir.strip_prefix(project).ok()?, source)?;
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

/// Matches build info its owning config claims, recorded consistently by TypeScript,
/// whose first readable local root source still has the recorded hash, if that is SHA-256.
pub(crate) fn matches(path: &Path, scope: &Path) -> bool {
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
    let version = info.version.split_once('.').is_some_and(|(major, rest)| {
        matches!(major, "5" | "6" | "7")
            && rest.split_once('.').is_some_and(|(minor, patch)| {
                crate::rules::digits(minor) && crate::rules::digits(patch)
            })
    });
    if !version || info.file_names.len() != info.file_infos.len() {
        return false;
    }
    let consistent_options = match layout {
        Layout::Default { out_dir, root_dir } => {
            let Ok(dir) = parent.strip_prefix(project) else {
                return false;
            };
            info.options.ts_build_info_file.is_none()
                && info.options.out_file.is_none()
                && agrees(out_dir.as_deref(), info.options.out_dir.as_deref(), dir)
                && agrees(root_dir.as_deref(), info.options.root_dir.as_deref(), dir)
        }
        Layout::Explicit => info
            .options
            .ts_build_info_file
            .as_deref()
            .and_then(literal_file)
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
            matching_source = Some(if info.version.starts_with('7') {
                lower_hex(hash.as_bytes(), 32)
            } else {
                *hash == format!("{:x}", Sha256::digest(&bytes))
            });
        }
    }
    matching_source == Some(true)
}
