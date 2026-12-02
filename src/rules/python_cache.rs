//! Strict recognition of pip's project-local persistent wheel cache.
use super::{Context, Match};
use serde::Deserialize;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const ORIGIN_LIMIT: u64 = 16 * 1024;
const WHEEL_TAIL_LIMIT: usize = 65_557;

#[derive(Deserialize)]
struct Origin {
    url: String,
    archive_info: Option<ArchiveInfo>,
}
#[derive(Deserialize)]
struct ArchiveInfo {
    hashes: Option<std::collections::BTreeMap<String, String>>,
}

pub(super) fn recognize(ctx: &Context<'_>, scope: &Path) -> crate::Result<Option<Match>> {
    let Some((project, pip, cache_leaf)) = pip_layout(ctx.output) else {
        return Ok(None);
    };
    if !project.starts_with(scope) {
        return Ok(None);
    }
    if std::env::var_os("HOME").is_some_and(|home| is_home_root(project, Path::new(&home))) {
        return Ok(None);
    }
    // The .cache/pip directory must be directly owned by this project, not
    // merely found somewhere below an unrelated ancestor or scan root.
    if !has_project_marker(project) || !pip.is_dir() {
        return Ok(None);
    }
    let _ = cache_leaf;
    let origin_path = ctx.output.join("origin.json");
    let Some(data) = read_bounded_nofollow(&origin_path, ORIGIN_LIMIT)? else {
        return Ok(None);
    };
    let Ok(origin) = serde_json::from_slice::<Origin>(&data) else {
        return Ok(None);
    };
    let Some(url) = origin.url.strip_prefix("https://files.pythonhosted.org/") else {
        return Ok(None);
    };
    if url.is_empty() || url.starts_with('/') || url.contains('@') || url.contains('#') {
        return Ok(None);
    }
    let sha256_ok = origin
        .archive_info
        .and_then(|a| a.hashes)
        .and_then(|h| h.get("sha256").cloned())
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    if !sha256_ok {
        return Ok(None);
    }

    let mut count = 0;
    for entry in fs::read_dir(ctx.output)? {
        let entry = entry?;
        if entry.file_name() == "origin.json" {
            continue;
        }
        let ty = entry.file_type()?;
        if !ty.is_file()
            || !entry.file_name().to_str().is_some_and(valid_wheel)
            || !zip_wheel(&entry.path())?
        {
            return Ok(None);
        }
        count += 1;
    }
    Ok((count > 0).then(|| {
        Match::cache("pip can redownload the public PyPI source archive and rebuild cached wheels")
    }))
}

/// Return project root, pip cache root, and final hash component iff exactly
/// `.cache/pip/wheels/aa/bb/cc/<50 hex>` is present without symlink ancestry.
fn pip_layout(output: &Path) -> Option<(&Path, &Path, &str)> {
    let leaf = output.file_name()?.to_str()?;
    if leaf.len() != 50 || !hex(leaf) || !output.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let c = output.parent()?;
    let b = c.parent()?;
    let a = b.parent()?;
    let wheels = a.parent()?;
    if c.file_name()?.to_str()?.len() != 2
        || !hex(c.file_name()?.to_str()?)
        || b.file_name()?.to_str()?.len() != 2
        || !hex(b.file_name()?.to_str()?)
        || a.file_name()?.to_str()?.len() != 2
        || !hex(a.file_name()?.to_str()?)
        || wheels.file_name()? != "wheels"
    {
        return None;
    }
    let pip = wheels.parent()?;
    let dotcache = pip.parent()?;
    let project = dotcache.parent()?;
    if pip.file_name()? != "pip" || dotcache.file_name()? != ".cache" {
        return None;
    }
    for path in [c, b, a, wheels, pip, dotcache, project] {
        if path.symlink_metadata().ok()?.file_type().is_symlink() {
            return None;
        }
    }
    Some((project, pip, leaf))
}

fn hex(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn regular(dir: &Path, name: &str) -> bool {
    dir.join(name).symlink_metadata().is_ok_and(|m| m.is_file())
}
fn has_project_marker(project: &Path) -> bool {
    [
        "pyproject.toml",
        "setup.py",
        "setup.cfg",
        "requirements.txt",
        "Pipfile",
        "uv.lock",
    ]
    .iter()
    .any(|name| regular(project, name))
}
fn is_home_root(project: &Path, home: &Path) -> bool {
    project == home
}

fn read_bounded_nofollow(path: &Path, limit: u64) -> std::io::Result<Option<Vec<u8>>> {
    let metadata = match path.symlink_metadata() {
        Ok(m) if m.is_file() && m.len() <= limit => m,
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        match fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(f) => f,
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    || e.raw_os_error() == Some(libc::ELOOP) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        }
    };
    #[cfg(not(unix))]
    let file = fs::File::open(path)?;
    let actual = file.metadata()?;
    if !actual.is_file() || actual.len() != metadata.len() || actual.len() > limit {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(actual.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

fn valid_wheel(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".whl") else {
        return false;
    };
    let p: Vec<_> = stem.split('-').collect();
    (p.len() == 5 || p.len() == 6)
        && p.iter().all(|x| {
            !x.is_empty()
                && x.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        })
}

/// Check normal ZIP local-header, central-directory, and EOCD indicators
/// without loading potentially large cached wheels into memory.
fn zip_wheel(path: &Path) -> std::io::Result<bool> {
    let mut f = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let len = f.metadata()?.len();
    if len < 22 {
        return Ok(false);
    }
    let mut head = [0; 4];
    f.read_exact(&mut head)?;
    if head != *b"PK\x03\x04" {
        return Ok(false);
    }
    let n = len.min(WHEEL_TAIL_LIMIT as u64) as usize;
    f.seek(SeekFrom::End(-(n as i64)))?;
    let mut tail = vec![0; n];
    f.read_exact(&mut tail)?;
    Ok(tail.windows(4).any(|w| w == b"PK\x01\x02")
        && tail.windows(4).rposition(|w| w == b"PK\x05\x06").is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn pip_sha224_layout_and_real_pip_generated_fixture() {
        let temp = tempdir().unwrap();
        let root = temp.path().join("project");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("pyproject.toml"), "[project]\n").unwrap();
        let entry = root
            .join(".cache/pip/wheels/22/0a/38/b92bbb8e8f66d174bbe011bdb9090e7fa96534e3db244c4919");
        fs::create_dir_all(&entry).unwrap();
        fs::copy(
            "tests/fixtures/pip-wheel.whl",
            entry.join("sampleproject-4.0.0-py3-none-any.whl"),
        )
        .unwrap();
        fs::copy("tests/fixtures/pip-origin.json", entry.join("origin.json")).unwrap();
        let parent = entry.parent().unwrap().to_path_buf();
        let output = entry.clone();
        let name = output.file_name().unwrap().to_str().unwrap();
        let ctx = Context {
            parent: &parent,
            output: &output,
            name,
        };
        assert!(recognize(&ctx, &root).unwrap().is_some());
    }

    #[test]
    fn fixture_table_rejects_near_misses() {
        let cases = [
            (
                "private host",
                r#"{"url":"https://private.example/a.tar.gz","archive_info":{"hashes":{"sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}}"#,
            ),
            (
                "local file",
                r#"{"url":"file:///tmp/a.tar.gz","archive_info":{"hashes":{"sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}}"#,
            ),
            (
                "bad hash",
                r#"{"url":"https://files.pythonhosted.org/a.tar.gz","archive_info":{"hashes":{"sha256":"abc"}}}"#,
            ),
        ];
        for (label, origin_json) in cases {
            let temp = tempdir().unwrap();
            let root = temp.path().join("project");
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("requirements.txt"), "").unwrap();
            let entry = root.join(
                ".cache/pip/wheels/22/0a/38/b92bbb8e8f66d174bbe011bdb9090e7fa96534e3db244c4919",
            );
            fs::create_dir_all(&entry).unwrap();
            fs::copy(
                "tests/fixtures/pip-wheel.whl",
                entry.join("sampleproject-4.0.0-py3-none-any.whl"),
            )
            .unwrap();
            fs::write(entry.join("origin.json"), origin_json).unwrap();
            let parent = entry.parent().unwrap().to_path_buf();
            let name = entry.file_name().unwrap().to_str().unwrap();
            let ctx = Context {
                parent: &parent,
                output: &entry,
                name,
            };
            assert!(recognize(&ctx, &root).unwrap().is_none(), "{label}");
        }
    }

    #[test]
    fn scan_scope_does_not_authorize_project_marker_above_scope() {
        let temp = tempdir().unwrap();
        let root = temp.path().join("project");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("pyproject.toml"), "").unwrap();
        let entry = root
            .join(".cache/pip/wheels/22/0a/38/b92bbb8e8f66d174bbe011bdb9090e7fa96534e3db244c4919");
        fs::create_dir_all(&entry).unwrap();
        fs::copy(
            "tests/fixtures/pip-wheel.whl",
            entry.join("sampleproject-4.0.0-py3-none-any.whl"),
        )
        .unwrap();
        fs::copy("tests/fixtures/pip-origin.json", entry.join("origin.json")).unwrap();
        let parent = entry.parent().unwrap().to_path_buf();
        let name = entry.file_name().unwrap().to_str().unwrap();
        let ctx = Context {
            parent: &parent,
            output: &entry,
            name,
        };
        assert!(recognize(&ctx, &root.join("sub")).unwrap().is_none());
    }

    #[test]
    fn marker_must_be_directly_owned_and_home_cache_is_never_project_local() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("pyproject.toml"), "").unwrap();
        let project = root.join("nested");
        fs::create_dir_all(&project).unwrap();
        let entry = project
            .join(".cache/pip/wheels/22/0a/38/b92bbb8e8f66d174bbe011bdb9090e7fa96534e3db244c4919");
        fs::create_dir_all(&entry).unwrap();
        fs::copy(
            "tests/fixtures/pip-wheel.whl",
            entry.join("sampleproject-4.0.0-py3-none-any.whl"),
        )
        .unwrap();
        fs::copy("tests/fixtures/pip-origin.json", entry.join("origin.json")).unwrap();
        let parent = entry.parent().unwrap().to_path_buf();
        let name = entry.file_name().unwrap().to_str().unwrap();
        let ctx = Context {
            parent: &parent,
            output: &entry,
            name,
        };
        assert!(recognize(&ctx, root).unwrap().is_none());

        assert!(is_home_root(root, root));
    }
}
