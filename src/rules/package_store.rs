//! npm's project-owned cacache content blobs.
use super::Match;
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
pub(super) fn recognize_scoped(parent: &Path, output: &Path, scope: &Path) -> Option<Match> {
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
        let digest = format!("{first}{second}{name}");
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
    let project = cacache.parent()?.parent()?;
    if !project.starts_with(scope) {
        return None;
    }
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

fn lock_hashes(project: &Path) -> Option<HashSet<String>> {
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
                    && digest.len() == 64
                {
                    hashes.insert(digest.iter().map(|b| format!("{b:02x}")).collect());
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

fn verify_blob(path: &Path, expected: &str) -> bool {
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    if !meta.is_file() || meta.len() > BLOB_LIMIT {
        return false;
    }
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        match fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(file) => file,
            Err(_) => return false,
        }
    };
    #[cfg(not(unix))]
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return false,
    };
    let Ok(actual) = file.metadata() else {
        return false;
    };
    if !actual.is_file() || actual.len() != meta.len() || actual.len() > BLOB_LIMIT {
        return false;
    }
    let mut hasher = Sha512::new();
    let mut limited = (&mut file).take(BLOB_LIMIT + 1);
    if std::io::copy(&mut limited, &mut hasher).is_err() {
        return false;
    }
    let digest = hasher.finalize();
    digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        == expected
}

fn read_regular(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .ok()?
    };
    #[cfg(not(unix))]
    let file = fs::File::open(path).ok()?;
    let actual = file.metadata().ok()?;
    if !actual.is_file() || actual.len() != meta.len() || actual.len() > limit {
        return None;
    }
    let mut bytes = Vec::with_capacity(actual.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn hex(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(recognize_scoped(first, shard, root).is_some());

        fs::write(&blob, b"tampered").unwrap();
        assert!(recognize_scoped(first, shard, root).is_none());
        fs::write(&blob, body).unwrap();
        fs::write(root.join(".npmrc"), "cache=../shared\n").unwrap();
        assert!(recognize_scoped(first, shard, root).is_none());
        fs::write(root.join(".npmrc"), "cache=./cache\n").unwrap();
        let lock = serde_json::json!({"packages":{"node_modules/p":{"resolved":"https://registry.example/p.tgz","integrity":format!("sha512-{}", STANDARD.encode(Sha512::digest(body)))}}});
        fs::write(
            root.join("package-lock.json"),
            serde_json::to_vec(&lock).unwrap(),
        )
        .unwrap();
        assert!(recognize_scoped(first, shard, root).is_none());
    }
}
