//! Safe, optional zstd archiving for individual files.
//!
//! Archives are written beside their source, verified by decompression, and
//! published without replacing an existing path. The source is removed only
//! after validation and durable publication.

pub(crate) mod eligible;

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;

const TEMP_PREFIX: &str = ".purgo-compress-";

/// Keep temporary files, archives, and keep markers outside the compression plan.
pub(crate) fn reserved(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zst"))
        || path.file_name().is_some_and(|name| {
            name == crate::tree::KEEP_MARKER
                || name.as_encoded_bytes().starts_with(TEMP_PREFIX.as_bytes())
        })
}

/// Return the conventional archive path for `path` (the original name plus `.zst`).
pub(crate) fn destination(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".zst");
    PathBuf::from(name)
}

/// Ensure the trusted `zstd` executable is available before beginning cleanup.
pub(crate) fn preflight() -> crate::Result<()> {
    let status = Command::new("zstd")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("compression requires zstd on PATH: {error}"))?;
    if !status.success() {
        return Err(io::Error::other("zstd --version failed").into());
    }
    Ok(())
}

/// Compress a regular file beside itself, removing it only after a verified,
/// collision-safe archive has been durably published.
///
/// Returns the archive's byte length when it is smaller, or `None` when the
/// archive is not worthwhile. `validate` must confirm the source is still
/// eligible; it is called immediately before publication and before unlinking.
pub(crate) fn archive(
    path: &Path,
    level: u8,
    stamp: &eligible::Stamp,
    validate: impl Fn() -> crate::Result<()>,
) -> crate::Result<Option<u64>> {
    validate()?;
    let dest = destination(path);
    if crate::present(&dest)? {
        return Err(format!("archive already exists: {dest:?}").into());
    }
    let parent = path.parent().ok_or("missing archive parent")?;
    #[cfg(unix)]
    let source = {
        use std::os::unix::fs::OpenOptionsExt;
        File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?
    };
    #[cfg(not(unix))]
    let source = File::open(path)?;
    let original = source.metadata()?;
    if original.len() != stamp.bytes {
        return Err("source length changed".into());
    }
    #[cfg(unix)]
    if &eligible::Stamp::snapshot(&original) != stamp {
        return Err("opened source changed since scan".into());
    }
    let compressed = NamedTempFile::with_prefix_in(TEMP_PREFIX, parent)?;
    if !eligible::provenance_matches(path, compressed.path())? {
        return Ok(None);
    }
    let status = Command::new("zstd")
        .arg("--check")
        .arg("--single-thread")
        .arg("-q")
        .arg("-c")
        .arg(format!("-{level}"))
        .stdin(source)
        .stdout(Stdio::from(compressed.reopen()?))
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!("zstd compression failed: {status}")).into());
    }
    let packed = compressed.as_file().metadata()?;
    if packed.len() >= original.len() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if packed.blocks() >= original.blocks() {
            return Ok(None);
        }
    }
    verify(path, compressed.path())?;
    compressed.as_file().sync_all()?;
    validate()?;
    let published = compressed
        .persist_noclobber(&dest)
        .map_err(|error| error.error)?;
    sync_parent(parent)?;
    validate()?;
    // Do not discard the source if its verified archive was replaced during revalidation.
    let current = fs::symlink_metadata(&dest)?;
    if !current.is_file()
        || !eligible::provenance_matches(path, &dest)?
        || current.len() != packed.len()
        || current.modified()? != packed.modified()?
        || crate::tree::Identity::from_metadata(&current)
            != crate::tree::Identity::from_metadata(&published.metadata()?)
    {
        return Err(format!("published archive changed: {dest:?}").into());
    }
    fs::remove_file(path)?;
    sync_parent(parent)?;
    Ok(Some(packed.len()))
}

/// Stream decoded bytes against the original; a failed child or truncated stream never verifies.
fn verify(source: &Path, archive: &Path) -> crate::Result<()> {
    let mut child = Command::new("zstd")
        .arg("-d")
        .arg("-q")
        .arg("-c")
        .arg("--")
        .arg(archive)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut output = child.stdout.take().expect("piped stdout");
    let result = (|| -> crate::Result<()> {
        let mut input = File::open(source)?;
        let mut a = [0u8; 64 * 1024];
        let mut b = [0u8; 64 * 1024];
        loop {
            let an = input.read(&mut a)?;
            if an == 0 {
                if output.read(&mut b)? != 0 {
                    return Err(
                        io::Error::other("zstd verification has extra decoded bytes").into(),
                    );
                }
                break;
            }
            output.read_exact(&mut b[..an])?;
            if a[..an] != b[..an] {
                return Err(io::Error::other("zstd verification did not match source").into());
            }
        }
        Ok(())
    })();
    drop(output);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    if !status.success() {
        return Err(io::Error::other("zstd decompression verification failed").into());
    }
    Ok(())
}

/// Persist publication before unlinking the original; propagate directory-open and sync errors.
fn sync_parent(parent: &Path) -> io::Result<()> {
    File::open(parent)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_appends_suffix() {
        assert_eq!(
            destination(Path::new("file.tar")),
            PathBuf::from("file.tar.zst")
        );
    }

    #[test]
    fn temp_prefix_is_reserved() {
        assert!(reserved(Path::new(".purgo-compress-temp")));
        assert!(reserved(Path::new("report.ZST")));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn late_collision_and_failed_final_check_keep_source() {
        if preflight().is_err() {
            return;
        }
        for fail_at in [2, 3] {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("log");
            let dest = destination(&path);
            let data = vec![b'x'; 256 * 1024];
            fs::write(&path, &data).unwrap();
            let stamp = eligible::Stamp::read(&path).unwrap().unwrap();
            let calls = std::cell::Cell::new(0);
            let result = archive(&path, 3, &stamp, || {
                calls.set(calls.get() + 1);
                if calls.get() == fail_at {
                    if fail_at == 2 {
                        fs::write(&dest, "other file")?;
                    } else {
                        return Err("source is now protected".into());
                    }
                }
                Ok(())
            });
            assert!(result.is_err());
            assert_eq!(fs::read(&path).unwrap(), data);
            if fail_at == 2 {
                assert_eq!(fs::read(&dest).unwrap(), b"other file");
            } else {
                verify(&path, &dest).unwrap();
            }
        }
    }
}
