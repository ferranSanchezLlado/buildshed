//! Entries of pip's persistent wheel cache, when a project keeps it locally.
use crate::rules::{Context, Match, ancestors_in_scope, any, hex};
use serde::Deserialize;
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

const ORIGIN_LIMIT: u64 = 16 * 1024;
const WHEEL_TAIL_LIMIT: usize = 65_557;
const PROJECT_MARKERS: &[&str] = &[
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "requirements.txt",
    "Pipfile",
    "uv.lock",
];

/// pip's `origin.json`, recording where the cached wheels came from.
#[derive(Deserialize)]
struct Origin {
    url: String,
    archive_info: ArchiveInfo,
}
#[derive(Deserialize)]
struct ArchiveInfo {
    hashes: std::collections::BTreeMap<String, String>,
}

/// Whether `project` is the user's home. Scan paths are canonical, so `$HOME`
/// is resolved too; a home reached through a symlink must still match.
fn is_home(project: &Path) -> bool {
    std::env::var_os("HOME").is_some_and(|home| {
        let home = Path::new(&home);
        project == home || home.canonicalize().is_ok_and(|home| project == home)
    })
}

/// Matches one cache entry built from a public PyPI archive, holding only wheels.
pub(crate) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    let Some(project) = pip_layout(ctx.output) else {
        return Ok(None);
    };
    // The cache must be owned by this project itself, not merely found below
    // an unrelated ancestor, the scan root, or the user's home.
    if !project.starts_with(ctx.scope) || is_home(project) || !any(project, PROJECT_MARKERS) {
        return Ok(None);
    }
    let Some(data) = read_bounded_nofollow(&ctx.output.join("origin.json"), ORIGIN_LIMIT)? else {
        return Ok(None);
    };
    let Ok(origin) = serde_json::from_slice::<Origin>(&data) else {
        return Ok(None);
    };
    let Some(url) = origin.url.strip_prefix("https://files.pythonhosted.org/") else {
        return Ok(None);
    };
    if url.is_empty()
        || url.starts_with('/')
        || url.contains(['@', '#'])
        || !origin
            .archive_info
            .hashes
            .get("sha256")
            .is_some_and(|s| hex(s.as_bytes(), 64))
    {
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

/// Return the project owning `.cache/pip/wheels/aa/bb/cc/<50 hex>` if every
/// directory from the project through the cache entry is a real directory.
fn pip_layout(output: &Path) -> Option<&Path> {
    let mut ancestors = output.ancestors();
    for length in [50, 2, 2, 2] {
        if !hex(ancestors.next()?.file_name()?.as_encoded_bytes(), length) {
            return None;
        }
    }
    for name in ["wheels", "pip", ".cache"] {
        if ancestors.next()?.file_name()? != name {
            return None;
        }
    }
    let project = ancestors.next()?;
    ancestors_in_scope(output, project)
        .all(|path| path.symlink_metadata().is_ok_and(|m| m.is_dir()))
        .then_some(project)
}

/// Reads a small regular file whose length stays stable between lookup and open.
/// Missing or unsuitable files are `None`; other I/O failures are errors.
fn read_bounded_nofollow(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let metadata = match path.symlink_metadata() {
        Ok(m) if m.is_file() && m.len() <= limit => m,
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let file = match crate::fs::open_regular(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let actual = file.metadata()?;
    if !actual.is_file() || actual.len() != metadata.len() || actual.len() > limit {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(actual.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

/// Accepts a five- or six-part wheel filename of ordinary characters.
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
fn zip_wheel(path: &Path) -> io::Result<bool> {
    let mut f = match crate::fs::open_regular(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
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
    use std::{fs, path::PathBuf};
    use tempfile::tempdir;

    /// A cache entry under `project` holding the real pip fixture wheel.
    fn cache_entry(project: &Path, origin: Option<&str>) -> PathBuf {
        let entry = project
            .join(".cache/pip/wheels/22/0a/38/b92bbb8e8f66d174bbe011bdb9090e7fa96534e3db244c4919");
        fs::create_dir_all(&entry).unwrap();
        fs::copy(
            "tests/fixtures/pip-wheel.whl",
            entry.join("sampleproject-4.0.0-py3-none-any.whl"),
        )
        .unwrap();
        match origin {
            Some(json) => fs::write(entry.join("origin.json"), json).unwrap(),
            None => {
                fs::copy("tests/fixtures/pip-origin.json", entry.join("origin.json")).unwrap();
            }
        }
        entry
    }

    fn check(entry: &Path, scope: &Path) -> Option<Match> {
        let ctx = Context {
            parent: entry.parent().unwrap(),
            output: entry,
            name: entry.file_name().unwrap().to_str().unwrap(),
            scope,
        };
        recognize(&ctx).unwrap()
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
            let entry = cache_entry(&root, Some(origin_json));
            assert!(check(&entry, &root).is_none(), "{label}");
        }
    }

    #[test]
    fn scan_scope_does_not_authorize_project_marker_above_scope() {
        let temp = tempdir().unwrap();
        let root = temp.path().join("project");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("pyproject.toml"), "").unwrap();
        let entry = cache_entry(&root, None);
        assert!(check(&entry, &root.join("sub")).is_none());
    }

    #[test]
    fn marker_must_be_directly_owned() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("pyproject.toml"), "").unwrap();
        let project = root.join("nested");
        fs::create_dir_all(&project).unwrap();
        let entry = cache_entry(&project, None);
        assert!(check(&entry, root).is_none());
    }
}
