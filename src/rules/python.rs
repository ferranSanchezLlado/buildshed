//! Recognizes Python environments, bytecode, and tool caches.
use super::{Context, any, file};
use std::{ffi::OsStr, fs, io::Read, path::Path};

const CACHEDIR_SIGNATURE: &[u8; 43] = b"Signature: 8a477f597d28d172789f06886806bc55";

/// Python project metadata files.
pub(super) const MANIFESTS: &[&str] = &["pyproject.toml", "setup.py", "setup.cfg"];

/// Matches virtual environments and source-backed Python/tool cache directories.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    let found = match ctx.name {
        ".venv" | "venv"
            if file(ctx.output, "pyvenv.cfg")
                && any(
                    ctx.parent,
                    &["requirements.txt", "uv.lock", "poetry.lock", "Pipfile.lock"],
                ) =>
        {
            Some(super::Match::cache(
                "recreate the virtualenv and install the project's declared dependencies",
            ))
        }
        ".pytest_cache" if has_valid_tag(ctx.output)? && file(ctx.output, "README.md") => {
            Some(super::Match::cache("pytest"))
        }
        "__pycache__" if has_bytecode(ctx.parent, ctx.output)? => Some(super::Match::build(
            "rebuild this directory from its Python source files",
        )),
        ".mypy_cache"
            if has_valid_tag(ctx.output)?
                && any(
                    ctx.parent,
                    &["pyproject.toml", "setup.cfg", "mypy.ini", ".mypy.ini"],
                ) =>
        {
            Some(super::Match::build("rerun mypy to recreate its cache"))
        }
        ".ruff_cache"
            if has_valid_tag(ctx.output)?
                && any(
                    ctx.parent,
                    &["pyproject.toml", "setup.cfg", "ruff.toml", ".ruff.toml"],
                ) =>
        {
            Some(super::Match::build("rerun Ruff to recreate its cache"))
        }
        _ => None,
    };
    Ok(found)
}

/// Requires a nonempty directory containing only regular bytecode files with sources.
fn has_bytecode(parent: &Path, dir: &Path) -> std::io::Result<bool> {
    let mut found = false;
    for item in fs::read_dir(dir)? {
        let item = item?;
        let kind = item.file_type()?;
        if !kind.is_file() || !has_matching_source(parent, &item.file_name())? {
            return Ok(false);
        }
        found = true;
    }
    Ok(found)
}

/// Validates a CPython bytecode filename and its corresponding regular source file.
fn has_matching_source(dir: &Path, filename: &OsStr) -> std::io::Result<bool> {
    let Some((module, cache_tag)) = filename
        .to_str()
        .and_then(|name| name.strip_suffix(".pyc"))
        .and_then(|stem| stem.rsplit_once(".cpython-"))
    else {
        return Ok(false);
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (version, opt) = cache_tag.split_once(".opt-").unwrap_or((cache_tag, "0"));
    if module.is_empty() || !digits(version) || !digits(opt) {
        return Ok(false);
    }
    let source = dir.join(format!("{module}.py"));
    let metadata = match fs::symlink_metadata(source) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    Ok(metadata.file_type().is_file())
}

/// Checks for the standard cache-directory tag signature without following symlinks.
pub(super) fn has_valid_tag(dir: &Path) -> std::io::Result<bool> {
    let mut file = match crate::compression::open_source(&dir.join("CACHEDIR.TAG")) {
        Ok(file) => file,
        Err(_) => return Ok(false),
    };
    let mut prefix = [0; CACHEDIR_SIGNATURE.len()];
    match file.read_exact(&mut prefix) {
        Ok(()) => Ok(&prefix == CACHEDIR_SIGNATURE),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

// Generated reports are only review candidates: retain them unless explicitly
// inspected. Keep this predicate filename-only and narrow to conventional outputs.
/// Identifies conventional Python coverage and test reports for manual review.
pub(super) fn review_file(name: &OsStr) -> bool {
    matches!(
        name.to_str(),
        Some(".coverage" | "coverage.xml" | "junit.xml" | "pytest.xml")
    )
}

#[cfg(test)]
mod tests {
    use super::{CACHEDIR_SIGNATURE, has_valid_tag};
    use crate::rules::{NestedProjectPolicy, recognize};
    use std::{fs, path::Path};
    use tempfile::tempdir;

    fn setup(name: &str) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let root = tempdir().unwrap();
        let parent = root.path().join("project");
        let output = parent.join(name);
        fs::create_dir_all(&output).unwrap();
        (root, parent, output)
    }

    fn assert_build(parent: &Path, output: &Path) {
        let found = recognize(parent, output).unwrap().unwrap();
        assert_eq!(found.nested_projects, NestedProjectPolicy::Protect);
    }

    #[test]
    fn bytecode_requires_only_matching_source_backed_cpython_caches() {
        let (_root, parent, output) = setup("__pycache__");
        fs::write(parent.join("module.py"), "").unwrap();
        fs::write(output.join("module.cpython-311.pyc"), "").unwrap();
        fs::write(output.join("module.cpython-311.opt-1.pyc"), "").unwrap();
        assert_build(&parent, &output);

        fs::write(output.join("stray"), "").unwrap();
        assert!(recognize(&parent, &output).unwrap().is_none());
    }

    #[test]
    fn bytecode_rejects_orphans_directories_and_symlinks() {
        let (_root, parent, output) = setup("__pycache__");
        fs::write(output.join("orphan.cpython-311.pyc"), "").unwrap();
        assert!(recognize(&parent, &output).unwrap().is_none());
        fs::write(parent.join("orphan.py"), "").unwrap();
        assert_build(&parent, &output);
        fs::create_dir(output.join("nested")).unwrap();
        assert!(recognize(&parent, &output).unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn bytecode_rejects_symlink_entries_and_sources() {
        use std::os::unix::fs::symlink;
        let (_root, parent, output) = setup("__pycache__");
        fs::write(parent.join("module.py"), "").unwrap();
        symlink(
            parent.join("module.py"),
            output.join("module.cpython-311.pyc"),
        )
        .unwrap();
        assert!(recognize(&parent, &output).unwrap().is_none());
        fs::remove_file(output.join("module.cpython-311.pyc")).unwrap();
        fs::write(output.join("module.cpython-311.pyc"), "").unwrap();
        fs::remove_file(parent.join("module.py")).unwrap();
        symlink(
            output.join("module.cpython-311.pyc"),
            parent.join("module.py"),
        )
        .unwrap();
        assert!(recognize(&parent, &output).unwrap().is_none());
    }

    #[test]
    fn tool_caches_need_owner_and_standard_tag_signature() {
        for (name, owner) in [(".ruff_cache", "ruff.toml"), (".mypy_cache", "mypy.ini")] {
            let (_root, parent, output) = setup(name);
            fs::write(parent.join(owner), "").unwrap();
            fs::write(output.join("CACHEDIR.TAG"), b"").unwrap();
            assert!(recognize(&parent, &output).unwrap().is_none());
            fs::write(
                output.join("CACHEDIR.TAG"),
                b"Signature: 8a477f597d28d172789f06886806bc55\n",
            )
            .unwrap();
            assert_build(&parent, &output);
        }
    }

    #[test]
    fn pytest_cache_requires_exact_signature_prefix() {
        let (_root, parent, output) = setup(".pytest_cache");
        fs::write(output.join("README.md"), "").unwrap();
        fs::write(
            output.join("CACHEDIR.TAG"),
            b"Signature: 8a477f597d28d172789f06886806bc55",
        )
        .unwrap();
        assert!(recognize(&parent, &output).unwrap().is_some());
        fs::write(
            output.join("CACHEDIR.TAG"),
            b"Signature: 8a477f597d28d172789f06886806bc5X",
        )
        .unwrap();
        assert!(recognize(&parent, &output).unwrap().is_none());
    }

    #[test]
    fn cache_tag_prefix_is_bounded_and_requires_regular_file() {
        let (_root, _parent, output) = setup("cache");
        let tag = output.join("CACHEDIR.TAG");
        fs::write(
            &tag,
            [CACHEDIR_SIGNATURE.as_slice(), &[0; 1024 * 1024]].concat(),
        )
        .unwrap();
        assert!(has_valid_tag(&output).unwrap());
        fs::write(&tag, b"short").unwrap();
        assert!(!has_valid_tag(&output).unwrap());
        fs::remove_file(&tag).unwrap();
        fs::create_dir(&tag).unwrap();
        assert!(!has_valid_tag(&output).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn cache_tag_rejects_symlink() {
        use std::os::unix::fs::symlink;
        let (_root, _parent, output) = setup("cache");
        let external = output.with_extension("tag");
        fs::write(&external, CACHEDIR_SIGNATURE).unwrap();
        symlink(external, output.join("CACHEDIR.TAG")).unwrap();
        assert!(!has_valid_tag(&output).unwrap());
    }
}
