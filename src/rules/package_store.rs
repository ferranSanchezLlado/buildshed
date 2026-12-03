//! npm's project-owned cacache content blobs.
use super::Match;
use crate::file_io::read_regular;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha512};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const LOCK_LIMIT: u64 = 32 * 1024 * 1024;
const BLOB_LIMIT: u64 = 512 * 1024 * 1024;

/// Match a complete cacache shard (`content-v2/sha512/aa/bb`).
/// Each file in the shard is independently verified against its SHA-512 name
/// and a public-registry lockfile entry before the shard can be removed.
pub(super) fn recognize(ctx: &super::Context<'_>) -> Option<Match> {
    let (parent, output, scope) = (ctx.parent, ctx.output, ctx.scope);
    let second = output.file_name()?.to_str()?;
    let first = parent.file_name()?.to_str()?;
    if second.len() != 2 || first.len() != 2 || !hex(first) || !hex(second) {
        return None;
    }
    let content = parent.parent()?;
    if content.file_name()? != "sha512" || content.parent()?.file_name()? != "content-v2" {
        return None;
    }
    let project = project_for_cache(content.parent()?.parent()?, scope)?;
    let expected = lock_hashes(&project)?;
    let dir_meta = output.symlink_metadata().ok()?;
    if !dir_meta.is_dir() {
        return None;
    }
    let mut count = 0usize;
    for entry in fs::read_dir(output).ok()? {
        let entry = entry.ok()?;
        if !entry.file_type().ok()?.is_file() {
            return None;
        }
        let name = entry.file_name();
        let name = name.to_str()?;
        if name.len() != 124 || !hex(name) {
            return None;
        }
        let filename_hash = format!("{first}{second}{name}");
        let mut digest = [0; 64];
        for (byte, offset) in digest.iter_mut().zip((0..128).step_by(2)) {
            *byte = u8::from_str_radix(&filename_hash[offset..offset + 2], 16).ok()?;
        }
        if !expected.contains(&digest) || !verify_blob(&entry.path(), &digest) {
            return None;
        }
        count += 1;
    }
    (count != 0).then(|| Match::cache("npm install (npm will refetch missing cache blobs)"))
}

fn project_for_cache(cacache: &Path, scope: &Path) -> Option<PathBuf> {
    if cacache.file_name()? != "_cacache" {
        return None;
    }
    let cache_dir = cacache.parent()?;
    // Even an explicit setting must not turn a user's normal shared cache into a project cache.
    let shared = match cache_dir.file_name()?.to_str()? {
        ".npm" => std::env::var_os("HOME"),
        "npm-cache" => std::env::var_os("LOCALAPPDATA"),
        _ => None,
    };
    if shared
        .and_then(|dir| PathBuf::from(dir).canonicalize().ok())
        .as_deref()
        == cache_dir.parent()
    {
        return None;
    }
    let project = cache_dir
        .ancestors()
        .take_while(|p| p.starts_with(scope))
        .find(|p| super::any(p, &["package.json", "package-lock.json"]))?;
    let env_cache =
        std::env::var_os("npm_config_cache").or_else(|| std::env::var_os("NPM_CONFIG_CACHE"));
    if let Some(value) = env_cache {
        let configured = PathBuf::from(value);
        let configured = if configured.is_absolute() {
            configured
        } else {
            project.join(configured)
        };
        return (configured.join("_cacache") == cacache && configured.starts_with(project))
            .then(|| project.to_owned());
    }
    let cfg = read_regular(&project.join(".npmrc"), 1024 * 1024)?;
    let text = std::str::from_utf8(&cfg).ok()?;
    // Accept a single literal local cache setting only. No interpolation,
    // home expansion, environment values, or ambiguous duplicate assignments.
    let values: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let line = line.split('#').next()?.trim();
            let (key, value) = line.split_once('=')?;
            (key.trim() == "cache").then_some(value.trim())
        })
        .collect();
    if values.len() != 1 {
        return None;
    }
    let configured = Path::new(values[0]);
    if configured.is_absolute()
        || values[0].is_empty()
        || values[0].contains('$')
        || values[0].contains('~')
    {
        return None;
    }
    let resolved = project.join(configured);
    (resolved.join("_cacache") == cacache && resolved.starts_with(project))
        .then_some(project.to_owned())
}

fn lock_hashes(project: &Path) -> Option<HashSet<[u8; 64]>> {
    let bytes = read_regular(&project.join("package-lock.json"), LOCK_LIMIT)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let mut hashes = HashSet::new();
    for (name, entry) in value.get("packages")?.as_object()? {
        if !name.contains("node_modules/")
            || !entry
                .get("resolved")
                .and_then(|v| v.as_str())
                .is_some_and(public_registry_url)
        {
            continue;
        }
        if let Some(integrity) = entry.get("integrity").and_then(|v| v.as_str()) {
            for token in integrity.split_whitespace() {
                if let Some(encoded) = token.strip_prefix("sha512-")
                    && let Ok(digest) = STANDARD.decode(encoded)
                    && let Ok(digest) = <[u8; 64]>::try_from(digest)
                {
                    hashes.insert(digest);
                }
            }
        }
    }
    Some(hashes)
}

fn public_registry_url(url: &str) -> bool {
    url.strip_prefix("https://registry.npmjs.org/")
        .is_some_and(|rest| {
            !rest.is_empty()
                && !rest.starts_with('/')
                && rest.contains("/-/")
                && rest.ends_with(".tgz")
        })
}

fn verify_blob(path: &Path, expected: &[u8; 64]) -> bool {
    let Ok(file) = crate::file_io::open_regular(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if meta.len() > BLOB_LIMIT {
        return false;
    }
    let mut hasher = Sha512::new();
    std::io::copy(&mut file.take(BLOB_LIMIT + 1), &mut hasher).ok() == Some(meta.len())
        && hasher.finalize().as_slice() == expected
}

fn hex(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::recognize_in_scope;
    use std::{fs, path::Path};
    use tempfile::tempdir;

    fn setup(root: &Path, body: &[u8], config: &str, url: &str) -> PathBuf {
        fs::write(root.join(".npmrc"), config).unwrap();
        let digest = Sha512::digest(body);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let b64 = STANDARD.encode(digest);
        let lock = serde_json::json!({"lockfileVersion":3,"packages":{"node_modules/p":{"resolved":url,"integrity":format!("sha512-{b64}")}}});
        fs::write(
            root.join("package-lock.json"),
            serde_json::to_vec(&lock).unwrap(),
        )
        .unwrap();
        let blob = root.join(format!(
            "cache/_cacache/content-v2/sha512/{}/{}/{}",
            &hex[..2],
            &hex[2..4],
            &hex[4..]
        ));
        fs::create_dir_all(blob.parent().unwrap()).unwrap();
        fs::write(&blob, body).unwrap();
        blob
    }

    #[test]
    fn actual_layout_requires_valid_content_public_lock_and_exact_local_config() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let body = b"deterministic npm cached tarball fixture";
        let blob = setup(
            root,
            body,
            "cache=./cache\n",
            "https://registry.npmjs.org/p/-/p-1.0.0.tgz",
        );
        let shard = blob.parent().unwrap();
        let first = shard.parent().unwrap();
        let recognize_shard = || recognize_in_scope(first, shard, root).unwrap();
        assert!(recognize_shard().is_some());

        fs::write(&blob, b"tampered").unwrap();
        assert!(recognize_shard().is_none());
        fs::write(&blob, body).unwrap();
        fs::write(root.join(".npmrc"), "cache=../shared\n").unwrap();
        assert!(recognize_shard().is_none());
        fs::write(root.join(".npmrc"), "cache=./cache\n").unwrap();
        let lock = serde_json::json!({"packages":{"node_modules/p":{"resolved":"https://registry.example/p.tgz","integrity":format!("sha512-{}", STANDARD.encode(Sha512::digest(body)))}}});
        fs::write(
            root.join("package-lock.json"),
            serde_json::to_vec(&lock).unwrap(),
        )
        .unwrap();
        assert!(recognize_shard().is_none());
    }

    #[test]
    fn nested_configured_cache_does_not_infer_authority_above_scope() {
        let tmp = tempdir().unwrap();
        let project = tmp.path();
        let blob = setup(
            project,
            b"example",
            "cache=.build/npm/cache",
            "https://registry.npmjs.org/p/-/p.tgz",
        );
        let nested = project.join(".build/npm");
        fs::create_dir_all(&nested).unwrap();
        fs::rename(project.join("cache"), nested.join("cache")).unwrap();
        let moved = nested.join(blob.strip_prefix(project).unwrap());
        let shard = moved.parent().unwrap();
        let recognize_shard =
            |scope| recognize_in_scope(shard.parent().unwrap(), shard, scope).unwrap();
        assert!(recognize_shard(project).is_some());
        assert!(recognize_shard(&nested).is_none());
    }
}
