//! Restore a `.zst` archive beside itself without invoking an external program.
//!
//! This works on Linux, macOS, and Windows. The source archive is never removed.

use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

/// Decode `archive` into the adjacent path obtained by removing its `.zst` suffix.
/// The destination is published atomically and is never replaced.
pub(crate) fn unpack(archive: &Path) -> crate::Result<()> {
    let dest = destination(archive)?;
    let parent = archive
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));

    let source = crate::file_io::open_regular(archive)?;
    if crate::file_io::present(&dest)? {
        return Err(format!("output already exists: {dest:?}").into());
    }

    let temp = NamedTempFile::with_prefix_in(crate::compression::TEMP_PREFIX, parent)?;
    #[cfg(windows)]
    if !crate::compression::unpack_security_matches(&source, temp.as_file())? {
        return Err("unpacked file would inherit different security settings".into());
    }
    zstd::stream::copy_decode(source, temp.as_file())?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(&dest).map_err(|error| error.error)?;
    Ok(())
}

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
    use std::fs::{self, File};
    use std::io::Write;

    fn archive(path: &Path, contents: &[u8]) {
        let mut encoder = zstd::stream::Encoder::new(File::create(path).unwrap(), 1).unwrap();
        encoder.write_all(contents).unwrap();
        encoder.finish().unwrap();
    }

    #[test]
    fn roundtrip_and_preserves_input() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("payload.zst");
        let bytes = b"restored without an external zstd binary";
        archive(&input, bytes);
        unpack(&input).unwrap();
        assert_eq!(fs::read(dir.path().join("payload")).unwrap(), bytes);
        assert!(input.exists());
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
