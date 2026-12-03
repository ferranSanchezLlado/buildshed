//! Strict recognition of project-local Julia precompile caches.
use super::{Context, Match};
use std::{fs, io::Read, path::Path};

pub(super) const MANIFESTS: &[&str] = &["Project.toml", "JuliaProject.toml"];

const JI_MAGIC: &[u8; 8] = b"\xfbjli\r\n\x1a\n";
const TOML_LIMIT: u64 = 4 * 1024 * 1024;
const JI_HEADER_LIMIT: u64 = 16 * 1024;
const SLUG_CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    let output = ctx.output;
    let Some((project, package_name, version_dir)) = project_layout(output) else {
        return Ok(None);
    };

    // Canonical containment prevents symlinked paths, alternate spellings and
    // a scan root nested inside/outside the actual owning project from granting
    // authority to this recognizer.
    let (Ok(real_output), Ok(real_scope), Ok(real_project)) = (
        output.canonicalize(),
        ctx.scope.canonicalize(),
        project.canonicalize(),
    ) else {
        return Ok(None);
    };
    if !real_output.starts_with(&real_scope) || !real_project.starts_with(&real_scope) {
        return Ok(None);
    }
    if is_global_depot(&real_output) {
        return Ok(None);
    }

    let Some(project_toml) = read_toml_marker(project, MANIFESTS)? else {
        return Ok(None);
    };
    let Some(manifest) = read_manifest(project, version_dir)? else {
        return Ok(None);
    };
    let mut identities = manifest_package_uuids(&manifest, package_name);
    if project_toml.get("name").and_then(toml::Value::as_str) == Some(package_name)
        && let Some(uuid) = project_toml.get("uuid").and_then(toml::Value::as_str)
        && valid_uuid(uuid)
    {
        identities.push(uuid.to_owned());
    }
    identities.sort_unstable();
    identities.dedup();
    if identities.is_empty() {
        return Ok(None);
    }
    let valid_slugs: Vec<_> = identities.iter().map(|uuid| package_slug(uuid)).collect();

    let mut matched = false;
    for entry in fs::read_dir(output)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_symlink() || ty.is_dir() || !ty.is_file() {
            return Ok(None);
        }
        let Some(filename) = entry.file_name().to_str().map(str::to_owned) else {
            return Ok(None);
        };
        let Some(slug) = ji_slug(&filename) else {
            return Ok(None);
        };
        if !valid_slugs.iter().any(|known| known == slug) {
            return Ok(None);
        }
        if !julia_ji_header(&entry.path())? {
            return Ok(None);
        }
        matched = true;
    }
    Ok(matched.then(|| Match::cache("Julia can regenerate project-local precompile caches")))
}

/// Exact PROJECT/.julia/compiled/vMAJOR.MINOR/Package shape.
fn project_layout(output: &Path) -> Option<(&Path, &str, &str)> {
    let package = output.file_name()?.to_str()?;
    if !valid_package_name(package) || !output.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let version = output.parent()?.file_name()?.to_str()?;
    if !valid_version_dir(version) {
        return None;
    }
    let compiled = output.parent()?.parent()?;
    let depot = compiled.parent()?;
    let project = depot.parent()?;
    if compiled.file_name()? != "compiled" || depot.file_name()? != ".julia" {
        return None;
    }
    for path in [output, output.parent()?, compiled, depot, project] {
        let metadata = path.symlink_metadata().ok()?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return None;
        }
    }
    Some((project, package, version))
}

fn valid_package_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn valid_version_dir(name: &str) -> bool {
    let Some(version) = name.strip_prefix('v') else {
        return false;
    };
    let mut pieces = version.split('.');
    pieces
        .next()
        .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && pieces
            .next()
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && pieces.next().is_none()
}

fn read_toml_marker(dir: &Path, names: &[&str]) -> crate::Result<Option<toml::Value>> {
    for name in names {
        let path = dir.join(name);
        let Some(bytes) = crate::file_io::read_regular(&path, TOML_LIMIT) else {
            continue;
        };
        if let Ok(value) = toml::from_str::<toml::Value>(&String::from_utf8_lossy(&bytes)) {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn read_manifest(project: &Path, version_dir: &str) -> crate::Result<Option<toml::Value>> {
    let Some(version) = version_dir.strip_prefix('v') else {
        return Ok(None);
    };
    let candidates = [
        format!("Manifest-v{version}.toml"),
        format!("JuliaManifest-v{version}.toml"),
        "Manifest.toml".to_owned(),
        "JuliaManifest.toml".to_owned(),
    ];
    for name in candidates {
        let Some(bytes) = crate::file_io::read_regular(&project.join(name), TOML_LIMIT) else {
            continue;
        };
        if let Ok(parsed) = toml::from_str::<toml::Value>(&String::from_utf8_lossy(&bytes))
            && !parsed.as_table().is_none_or(|table| table.is_empty())
            && manifest_version_matches(&parsed, version)
        {
            return Ok(Some(parsed));
        }
    }
    Ok(None)
}

fn manifest_version_matches(manifest: &toml::Value, cache_version: &str) -> bool {
    let Some(declared) = manifest.get("julia_version").and_then(toml::Value::as_str) else {
        return true;
    };
    let Some((major, minor)) = declared.split_once('.') else {
        return false;
    };
    let Some((cache_major, cache_minor)) = cache_version.split_once('.') else {
        return false;
    };
    major == cache_major && minor.split('.').next() == Some(cache_minor)
}

fn manifest_package_uuids(manifest: &toml::Value, package: &str) -> Vec<String> {
    let mut found = Vec::new();
    // Manifest format 2: [deps] -> package -> [[package]] entries.
    if let Some(entries) = manifest.get("deps").and_then(|deps| deps.get(package)) {
        push_uuid_entries(entries, &mut found);
    }
    // Legacy manifest format 1: [[package]] at the root.
    if let Some(entries) = manifest.get(package) {
        push_uuid_entries(entries, &mut found);
    }
    found
}

fn push_uuid_entries(value: &toml::Value, found: &mut Vec<String>) {
    let entries: Vec<&toml::Value> = match value {
        toml::Value::Array(items) => items.iter().collect(),
        toml::Value::Table(_) => vec![value],
        _ => Vec::new(),
    };
    for entry in entries {
        if let Some(uuid) = entry.get("uuid").and_then(toml::Value::as_str)
            && valid_uuid(uuid)
        {
            found.push(uuid.to_ascii_lowercase());
        }
    }
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// Julia Base.package_slug: CRC32c(UUID.value), then five radix-62 digits.
fn package_slug(uuid: &str) -> String {
    let hex: String = uuid.chars().filter(|c| *c != '-').collect();
    let mut value = u128::from_str_radix(&hex, 16).expect("validated UUID");
    let mut crc = !0u32;
    // Julia's _crc32c(::UInt128) consumes the low byte first.
    for _ in 0..16 {
        crc ^= value as u8 as u32;
        value >>= 8;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0x82f63b78 & (0u32.wrapping_sub(crc & 1)));
        }
    }
    crc = !crc;
    let mut slug = String::with_capacity(5);
    for _ in 0..5 {
        let digit = (crc % 62) as usize;
        slug.push(SLUG_CHARS[digit] as char);
        crc /= 62;
    }
    slug
}

fn ji_slug(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".ji")?;
    let (slug, key) = stem.split_once('_')?;
    (slug.len() == 5
        && slug.bytes().all(|b| SLUG_CHARS.contains(&b))
        && !key.is_empty()
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    .then_some(slug)
}

fn julia_ji_header(path: &Path) -> crate::Result<bool> {
    let Ok(file) = crate::file_io::open_regular(path) else {
        return Ok(false);
    };
    let mut header = Vec::new();
    file.take(JI_HEADER_LIMIT).read_to_end(&mut header)?;
    if header.len() < 13 || &header[..8] != JI_MAGIC {
        return Ok(false);
    }
    let format = u16::from_le_bytes([header[8], header[9]]);
    let bom = [header[10], header[11]];
    let pointer_size = header[12];
    if !matches!(format, 12 | 18)
        || !(bom == [0xff, 0xfe] || bom == [0xfe, 0xff])
        || !matches!(pointer_size, 4 | 8)
    {
        return Ok(false);
    }
    let mut pos = 13;
    // Julia 1.10's format 12 header stores uname, arch, version, git branch
    // and commit, then a pkgimage byte. Format 18 stores uname, arch, version
    // and GC ABI, then flags (and optional branch/commit for pkgimages).
    for _ in 0..if format == 12 { 5 } else { 4 } {
        let Some(end) = header[pos..].iter().position(|byte| *byte == 0) else {
            return Ok(false);
        };
        if end == 0 {
            return Ok(false);
        }
        pos += end + 1;
    }
    if format == 12 {
        // A pkgimage .ji depends on its paired native image. Preserve it.
        return Ok(header.get(pos) == Some(&0) && header.len() >= pos + 25);
    }
    if header.len() < pos + 24 {
        return Ok(false);
    }
    let flags = u32::from_le_bytes(header[pos..pos + 4].try_into().unwrap());
    // Current upstream flags are pkgimage, split, and no-native. Keep
    // unknown or paired-image formats rather than risking a partial deletion.
    if flags & !0b111 != 0 || flags & 0b011 != 0 {
        return Ok(false);
    }
    Ok(header.len() >= pos + 24)
}

fn is_global_depot(output: &Path) -> bool {
    let Some(home) = std::env::var_os("HOME") else {
        return false;
    };
    let depot = std::path::PathBuf::from(home).join(".julia");
    depot
        .canonicalize()
        .is_ok_and(|real_depot| output.starts_with(real_depot))
}
