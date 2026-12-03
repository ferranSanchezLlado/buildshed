//! Recognizes a verified Terraform/OpenTofu provider package directory.
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use super::{Context, Match};

pub(super) const MANIFESTS: &[&str] = &[".terraform.lock.hcl"];

const LOCK_LIMIT: u64 = 1024 * 1024;
const PACKAGE_LIMIT: u64 = 256 * 1024 * 1024;

/// Checks one platform-specific provider directory, never its parent cache.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    if !valid_platform(ctx.name) {
        return Ok(None);
    }
    let version_dir = ctx.parent;
    let Some(provider_dir) = version_dir.parent() else {
        return Ok(None);
    };
    let Some(namespace_dir) = provider_dir.parent() else {
        return Ok(None);
    };
    let Some(host_dir) = namespace_dir.parent() else {
        return Ok(None);
    };
    let Some(providers) = host_dir
        .parent()
        .filter(|p| p.ends_with(".terraform/providers"))
    else {
        return Ok(None);
    };
    let Some(root) = providers
        .parent()
        .and_then(Path::parent)
        .filter(|p| p.starts_with(ctx.scope))
    else {
        return Ok(None);
    };
    let [Some(host), Some(namespace), Some(provider), Some(version)] =
        [host_dir, namespace_dir, provider_dir, version_dir]
            .map(|p| p.file_name().and_then(|n| n.to_str()))
    else {
        return Ok(None);
    };
    if !matches!(host, "registry.terraform.io" | "registry.opentofu.org")
        || !valid_component(namespace)
        || !valid_component(provider)
        || !valid_version(version)
        || !super::file(root, ".terraform.lock.hcl")
        || !has_config(root)
    {
        return Ok(None);
    }
    let Some(hashes) = lock_hashes(root, host, namespace, provider, version) else {
        return Ok(None);
    };
    let plain = format!("terraform-provider-{provider}");
    let expected_exe = format!("{plain}_v{version}");
    let Ok(entries) = fs::read_dir(ctx.output) else {
        return Ok(None);
    };
    if !entries.filter_map(Result::ok).any(|entry| {
        entry.file_type().is_ok_and(|ty| ty.is_file())
            && entry.file_name().to_str().is_some_and(|name| {
                is_provider_executable(name, &expected_exe)
                    || (host == "registry.opentofu.org"
                        && name.strip_suffix(".exe").unwrap_or(name) == plain)
            })
    }) {
        return Ok(None);
    }
    let Some(actual) = package_hash(ctx.output) else {
        return Ok(None);
    };
    if !hashes.iter().any(|expected| expected == &actual) {
        return Ok(None);
    }
    Ok(Some(Match::cache("terraform init or tofu init")))
}

fn is_provider_executable(name: &str, expected: &str) -> bool {
    let name = name.strip_suffix(".exe").unwrap_or(name);
    name == expected
        || name.strip_prefix(expected).is_some_and(|suffix| {
            suffix.starts_with("_x")
                && !suffix[2..].is_empty()
                && suffix[2..].bytes().all(|b| b.is_ascii_digit())
        })
}

fn has_config(root: &Path) -> bool {
    fs::read_dir(root).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "tf")
        })
    })
}

fn valid_component(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_version(s: &str) -> bool {
    let core = s.split_once('-').map_or(s, |(core, _)| core);
    let mut parts = core.split('.');
    parts
        .next()
        .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && parts.all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && !s.contains('/')
}

fn valid_platform(s: &str) -> bool {
    s.split_once('_').is_some_and(|(os, arch)| {
        !os.is_empty()
            && !arch.is_empty()
            && !arch.contains('_')
            && os.bytes().all(|b| b.is_ascii_alphanumeric())
            && arch.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// Parse only Terraform's canonical provider/version/hashes block subset.
/// Any unfamiliar syntax makes the whole lockfile ambiguous and therefore unusable.
fn lock_hashes(
    root: &Path,
    host: &str,
    namespace: &str,
    provider: &str,
    version: &str,
) -> Option<Vec<String>> {
    let bytes = crate::file_io::read_regular(&root.join(".terraform.lock.hcl"), LOCK_LIMIT)?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let target = format!("{host}/{namespace}/{provider}");
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("//"));
    let mut found = None;
    while let Some(header) = lines.next() {
        let address = quoted_value(header.strip_prefix("provider ")?.strip_suffix(" {")?)?;
        let mut selected = None;
        let mut hashes = None;
        loop {
            let line = lines.next()?;
            if line == "}" {
                break;
            }
            let (key, value) = line.split_once('=')?;
            let value = value.trim();
            match key.trim() {
                "version" if selected.is_none() => selected = Some(quoted_value(value)?),
                "constraints" => {
                    quoted_value(value)?;
                }
                "hashes" if hashes.is_none() => {
                    let mut entries = Vec::new();
                    if value == "[" {
                        loop {
                            let item = lines.next()?;
                            if item == "]" {
                                break;
                            }
                            entries.push(quoted_value(item.trim_end_matches(','))?.to_owned());
                        }
                    } else {
                        let values = value
                            .strip_prefix('[')?
                            .strip_suffix(']')?
                            .trim_end_matches(',');
                        for item in values.split(',') {
                            entries.push(quoted_value(item.trim())?.to_owned());
                        }
                    }
                    hashes = Some(entries);
                }
                _ => return None,
            }
        }
        if address == target {
            if found.is_some() || selected != Some(version) {
                return None;
            }
            found = Some(hashes?);
        }
    }
    found
}

fn quoted_value(s: &str) -> Option<&str> {
    let value = s.strip_prefix('"')?.strip_suffix('"')?;
    (!value.contains(['"', '\\'])).then_some(value)
}

/// Terraform h1 uses Go dirhash.Hash1: SHA256 of sorted file SHA256/name lines.
fn package_hash(directory: &Path) -> Option<String> {
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let entries = fs::read_dir(directory).ok()?;
    for entry in entries {
        let entry = entry.ok()?;
        let name = entry.file_name().into_string().ok()?;
        let kind = entry.file_type().ok()?;
        if !kind.is_file() || name.contains(['\n', '\r']) {
            return None;
        }
        files.push((name, entry.path()));
    }
    if files.is_empty() {
        return None;
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut total = 0u64;
    let mut list = Sha256::new();
    for (name, path) in files {
        let file = crate::file_io::open_regular(&path).ok()?;
        let length = file.metadata().ok()?.len();
        total = total.checked_add(length)?;
        if total > PACKAGE_LIMIT {
            return None;
        }
        let mut file_hash = Sha256::new();
        let copied = io::copy(&mut file.take(length.saturating_add(1)), &mut file_hash).ok()?;
        if copied != length {
            return None;
        }
        let digest = file_hash.finalize();
        list.update(format!("{digest:x}  {name}\n"));
    }
    Some(format!(
        "h1:{}",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, list.finalize())
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn setup() -> (tempfile::TempDir, PathBuf, String) {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let output = root
            .join(".terraform/providers/registry.terraform.io/hashicorp/null/3.2.2/darwin_arm64");
        fs::create_dir_all(&output).unwrap();
        fs::write(root.join("main.tf"), "terraform {}").unwrap();
        fs::write(
            output.join("terraform-provider-null_v3.2.2"),
            b"fixture package",
        )
        .unwrap();
        let hash = package_hash(&output).unwrap();
        fs::write(root.join(".terraform.lock.hcl"), format!(
            "provider \"registry.terraform.io/hashicorp/null\" {{\n  version = \"3.2.2\"\n  hashes = [\n    \"{hash}\",\n  ]\n}}\n"
        )).unwrap();
        (tmp, output, hash)
    }

    #[test]
    fn identifies_only_exact_lockfile_backed_platform_package_and_tampering_invalidates() {
        let (tmp, output, _) = setup();
        let ctx = Context {
            parent: output.parent().unwrap(),
            output: &output,
            name: "darwin_arm64",
            scope: tmp.path(),
        };
        assert_eq!(
            recognize(&ctx).unwrap(),
            Some(Match::cache("terraform init or tofu init"))
        );
        fs::write(output.join("terraform-provider-null_v3.2.2"), b"changed").unwrap();
        assert_eq!(recognize(&ctx).unwrap(), None);
    }

    #[test]
    fn rejects_wrong_provider_version_registry_extra_files_and_symlinks() {
        let (tmp, output, hash) = setup();
        let lock = tmp.path().join(".terraform.lock.hcl");
        let ctx = Context {
            parent: output.parent().unwrap(),
            output: &output,
            name: "darwin_arm64",
            scope: tmp.path(),
        };
        fs::write(&lock, format!("provider \"registry.terraform.io/hashicorp/random\" {{\n version = \"3.2.2\"\n hashes = [\"{hash}\"]\n}}\n")).unwrap();
        assert_eq!(recognize(&ctx).unwrap(), None);
        fs::write(&lock, format!("provider \"registry.terraform.io/hashicorp/null\" {{\n version = \"3.2.1\"\n hashes = [\"{hash}\"]\n}}\n")).unwrap();
        assert_eq!(recognize(&ctx).unwrap(), None);
        fs::write(&lock, format!("provider \"example.com/hashicorp/null\" {{\n version = \"3.2.2\"\n hashes = [\"{hash}\"]\n}}\n")).unwrap();
        assert_eq!(recognize(&ctx).unwrap(), None);
        fs::write(&lock, format!("provider \"registry.terraform.io/hashicorp/null\" {{\n version = \"3.2.2\"\n hashes = [\"{hash}\"]\n}}\n")).unwrap();
        fs::write(output.join("unexpected.txt"), "").unwrap();
        assert_eq!(recognize(&ctx).unwrap(), None);
    }

    #[test]
    fn ambiguous_lockfile_is_rejected() {
        let (tmp, output, hash) = setup();
        fs::write(tmp.path().join(".terraform.lock.hcl"), format!(
            "provider \"registry.terraform.io/hashicorp/null\" {{\n version = \"3.2.2\"\n hashes = [\"{hash}\",]\n mystery = true\n}}\n"
        )).unwrap();
        let ctx = Context {
            parent: output.parent().unwrap(),
            output: &output,
            name: "darwin_arm64",
            scope: tmp.path(),
        };
        assert_eq!(recognize(&ctx).unwrap(), None);
    }

    #[test]
    fn parses_aligned_lock_fields_and_windows_provider_binary_names() {
        assert!(is_provider_executable(
            "terraform-provider-null_v3.2.2_x5.exe",
            "terraform-provider-null_v3.2.2"
        ));
        assert!(!is_provider_executable(
            "terraform-provider-null_v3.2.20.exe",
            "terraform-provider-null_v3.2.2"
        ));
        let (tmp, output, hash) = setup();
        fs::write(
            tmp.path().join(".terraform.lock.hcl"),
            format!(
                "provider \"registry.terraform.io/hashicorp/null\" {{\n  version     = \"3.2.2\"\n  constraints = \"~> 3.2\"\n  hashes      = [\n    \"{hash}\",\n  ]\n}}\n"
            ),
        )
        .unwrap();
        let ctx = Context {
            parent: output.parent().unwrap(),
            output: &output,
            name: "darwin_arm64",
            scope: tmp.path(),
        };
        assert!(recognize(&ctx).unwrap().is_some());
    }
}
