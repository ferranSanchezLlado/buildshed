//! Restore a `.zst` archive beside itself without invoking an external program.
//!
//! This works on Linux, macOS, and Windows. The source archive is never removed.

use super::BUFFER;
use std::{
    fs::File,
    io::{self, BufReader, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

/// [`decode`] one archive, durably.
pub(crate) fn unpack(archive: &Path) -> crate::Result<(PathBuf, bool)> {
    let (restored, complete) = decode(archive, None)?;
    super::sync_dirs([&*restored].into_iter())?;
    Ok((restored, complete))
}

/// Decode `archive` into the adjacent path obtained by removing its `.zst` suffix,
/// unless that gives another number of bytes than `expected`.
/// The destination is published atomically, and is never replaced. Its bytes are
/// durable, but its name only after [`super::sync_dirs`]. Returns the restored path,
/// and whether it has all metadata of the archive.
pub(crate) fn decode(archive: &Path, expected: Option<u64>) -> crate::Result<(PathBuf, bool)> {
    let dest = destination(archive)?;
    let source = crate::fs::open_regular(archive)?;
    if crate::fs::present(&dest)? {
        return Err(format!("output already exists: {dest:?}").into());
    }

    let temp = NamedTempFile::with_prefix_in(super::TEMP_PREFIX, super::parent_dir(archive))?;
    // Do not expose the decoded bytes through a more permissive inherited descriptor.
    if !super::sys::security_matches(&source, temp.as_file())? {
        return Err("unpacked file would inherit different security settings".into());
    }
    decompress(&source, temp.as_file(), expected)?;
    let complete = super::sys::copy_metadata(&source, temp.as_file())?;
    super::sys::sync_before_publishing(temp.as_file())?;
    super::sys::publish(temp, &dest)?;
    Ok((dest, complete))
}

/// Decode `archive` like [`decode`], but only count the bytes. Archives made by
/// buildshed have a checksum, so this notices any damage.
pub(crate) fn test(archive: &Path, expected: Option<u64>) -> crate::Result<()> {
    decompress(&crate::fs::open_regular(archive)?, io::sink(), expected)
}

fn decompress(archive: &File, mut to: impl Write, expected: Option<u64>) -> crate::Result<()> {
    let bytes = zstd::stream::Decoder::new(archive)
        .and_then(|decoder| io::copy(&mut BufReader::with_capacity(BUFFER, decoder), &mut to))
        .map_err(|error| format!("not a valid zstd archive: {error}"))?;
    match expected {
        Some(size) if size != bytes => Err(format!("holds {bytes} bytes instead of {size}").into()),
        _ => Ok(()),
    }
}

/// Strips `.zst`, refusing names that would leave nothing, `.` or `..`.
fn destination(archive: &Path) -> crate::Result<PathBuf> {
    let name = archive.file_name().ok_or("archive has no filename")?;
    let stem = Path::new(name)
        .file_stem()
        .ok_or("archive name has no .zst suffix")?;
    if Path::new(name).extension() != Some(std::ffi::OsStr::new("zst"))
        || stem.is_empty()
        || stem == "."
        || stem == ".."
    {
        return Err("input filename must have a non-empty .zst suffix".into());
    }
    let mut output = archive.to_path_buf();
    output.set_file_name(stem);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn archive(path: &Path, contents: &[u8]) {
        let mut encoder = zstd::stream::Encoder::new(File::create(path).unwrap(), 1).unwrap();
        encoder.write_all(contents).unwrap();
        encoder.finish().unwrap();
    }

    #[test]
    fn truncated_input_does_not_publish_output() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("broken.zst");
        archive(&input, b"a payload long enough to truncate");
        let mut bytes = fs::read(&input).unwrap();
        bytes.truncate(bytes.len() - 3);
        fs::write(&input, bytes).unwrap();
        assert!(unpack(&input).is_err());
        assert!(!dir.path().join("broken").exists());
        assert!(input.exists());
    }

    #[test]
    fn rejects_trailing_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("trailing.zst");
        archive(&input, b"data");
        let mut bytes = fs::read(&input).unwrap();
        bytes.extend_from_slice(b"not another frame");
        fs::write(&input, bytes).unwrap();
        assert!(unpack(&input).is_err());
        assert!(!dir.path().join("trailing").exists());
    }

    #[cfg(unix)]
    #[test]
    fn collision_including_dangling_symlink_is_preserved() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("payload.zst");
        archive(&input, b"data");
        let output = dir.path().join("payload");
        symlink("missing-target", &output).unwrap();
        assert!(unpack(&input).is_err());
        assert!(
            fs::symlink_metadata(output)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn rejects_empty_derived_name_and_missing_suffix() {
        let dir = tempfile::tempdir().unwrap();
        for name in [".zst", "file"] {
            let input = dir.path().join(name);
            fs::write(&input, b"").unwrap();
            assert!(unpack(&input).is_err());
        }
    }
}
