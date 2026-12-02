//! Safe, optional zstd archiving for individual files.
//!
//! Archives are written beside their source, verified by decompression, and
//! published without replacing an existing path. The source is removed only
//! after validation and durable publication.

pub(crate) mod eligible;

#[cfg(windows)]
mod windows;

/// Unpacking must not expose the decoded bytes through a more permissive inherited descriptor.
#[cfg(windows)]
pub(crate) fn unpack_security_matches(source: &File, output: &File) -> io::Result<bool> {
    windows::security_matches(source, output)
}

use std::{
    fs::{self, File},
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(crate) const TEMP_PREFIX: &str = ".purgo-compress-";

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

/// Open a source for streaming without following the last path component.
/// On supported platforms, links and special files cannot become codec input.
pub(crate) fn open_source(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?
    };
    #[cfg(windows)]
    let file = windows::open_source(path)?;
    #[cfg(not(any(unix, windows)))]
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("input is not a regular file"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other("input is a reparse point"));
        }
    }
    Ok(file)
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
    let mut source = open_source(path)?;
    let original = source.metadata()?;
    if original.len() != stamp.bytes {
        return Err("source length changed".into());
    }
    #[cfg(unix)]
    if &eligible::Stamp::snapshot(&original) != stamp {
        return Err("opened source changed since scan".into());
    }
    #[cfg(windows)]
    if !windows::matches_stamp(&source, stamp)? {
        return Err("opened source changed since scan".into());
    }

    let mut compressed = NamedTempFile::with_prefix_in(TEMP_PREFIX, parent)?;
    if !eligible::provenance_matches(path, compressed.path())? {
        return Ok(None);
    }
    #[cfg(windows)]
    if !windows::security_matches(&source, compressed.as_file())? {
        return Ok(None);
    }

    let mut encoder = zstd::stream::Encoder::new(compressed.as_file_mut(), i32::from(level))?;
    encoder.include_checksum(true)?;
    io::copy(&mut source, &mut encoder)?;
    encoder.finish()?;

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
    #[cfg(windows)]
    if windows::allocated(compressed.as_file())? >= windows::allocated(&source)? {
        return Ok(None);
    }
    verify(&mut source, compressed.as_file_mut())?;
    compressed.as_file().sync_all()?;
    validate()?;

    #[cfg(windows)]
    let published = windows::publish(compressed, &dest)?;
    #[cfg(not(windows))]
    let published = compressed
        .persist_noclobber(&dest)
        .map_err(|error| error.error)?;

    #[cfg(not(windows))]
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
    let source_path_metadata = fs::symlink_metadata(path)?;
    if !source_path_metadata.is_file()
        || crate::tree::Identity::from_metadata(&source_path_metadata)
            != crate::tree::Identity::from_metadata(&original)
    {
        return Err(format!("source path changed before unlink: {path:?}").into());
    }
    #[cfg(windows)]
    {
        if !windows::same_file(&published, &dest)?
            || !windows::same_file(&source, path)?
            || !windows::security_matches(&source, &published)?
        {
            return Err(format!("source or published archive changed: {dest:?}").into());
        }
    }
    fs::remove_file(path)?;
    #[cfg(not(windows))]
    sync_parent(parent)?;
    // Windows publication uses write-through; directory syncing is not available
    // through the portable std API on that platform.
    Ok(Some(packed.len()))
}

/// Decode against the already-open source, requiring exact bytes and a complete
/// checksummed frame with no trailing bytes.
fn verify(source: &mut File, archive: &mut File) -> crate::Result<()> {
    source.seek(SeekFrom::Start(0))?;
    archive.seek(SeekFrom::Start(0))?;
    let reader = BufReader::new(archive);
    let mut decoder = zstd::stream::read::Decoder::with_buffer(reader)?.single_frame();
    let mut expected = [0_u8; 64 * 1024];
    let mut actual = [0_u8; 64 * 1024];
    loop {
        let n = source.read(&mut expected)?;
        if n == 0 {
            if decoder.read(&mut actual)? != 0 {
                return Err(io::Error::other("zstd verification has extra decoded bytes").into());
            }
            break;
        }
        decoder.read_exact(&mut actual[..n])?;
        if expected[..n] != actual[..n] {
            return Err(io::Error::other("zstd verification did not match source").into());
        }
    }
    // single_frame leaves the reader positioned at the end of the first frame.
    let mut reader = decoder.finish();
    let mut trailing = [0_u8; 1];
    if reader.read(&mut trailing)? != 0 {
        return Err(io::Error::other("zstd archive has trailing data").into());
    }
    Ok(())
}

/// Persist publication before unlinking the original; propagate directory-open and sync errors.
#[cfg(not(windows))]
fn sync_parent(parent: &Path) -> io::Result<()> {
    File::open(parent)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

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

    #[test]
    fn verifies_round_trip_and_rejects_truncation_corruption_and_trailing_data() {
        let dir = tempfile::tempdir().unwrap();
        let source_path = dir.path().join("source");
        let archive_path = dir.path().join("archive");
        let bytes = vec![b'x'; 200_000];
        fs::write(&source_path, &bytes).unwrap();
        let mut source = File::open(&source_path).unwrap();
        let mut archive = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&archive_path)
            .unwrap();
        let mut encoder = zstd::stream::Encoder::new(&mut archive, 3).unwrap();
        encoder.include_checksum(true).unwrap();
        encoder.write_all(&bytes).unwrap();
        encoder.finish().unwrap();
        verify(&mut source, &mut archive).unwrap();

        let valid = fs::read(&archive_path).unwrap();
        for damaged in [&valid[..valid.len() - 3], &valid[..valid.len() / 2]] {
            fs::write(&archive_path, damaged).unwrap();
            assert!(verify(&mut source, &mut archive).is_err());
        }
        let mut corrupt = valid.clone();
        let last = corrupt.len() - 5;
        corrupt[last] ^= 0x80;
        fs::write(&archive_path, corrupt).unwrap();
        assert!(verify(&mut source, &mut archive).is_err());

        let mut trailing = valid;
        trailing.extend_from_slice(b"trailing");
        fs::write(&archive_path, trailing).unwrap();
        assert!(verify(&mut source, &mut archive).is_err());
    }
}
