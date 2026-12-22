//! Safe, optional zstd archiving for individual files.
//!
//! [`archive`] writes `NAME.zst` beside its source and removes the source only
//! once the archive is verified, durable, and provably the file it wrote:
//!
//! ```text
//! validate ─▶ open source, match scan stamp ─▶ compress into a sibling temp file
//!                                                   │ under 5% saved, metadata lost? ▶ keep source
//!                                                   ▼
//!       verify: decode and compare every byte with the open source, then fsync
//!                                                   │
//!                                                   ▼
//! validate ─▶ publish without replacing anything, fsync directory ─▶ validate
//!                                                   │
//!                                                   ▼
//!   recheck: archive and source paths still name the files we hold open
//!                                                   │
//!                                                   ▼
//!                        unlink source, fsync directory
//! ```
//!
//! Platform specifics (stamps, ownership and security metadata, publication)
//! live in `unix` and `windows`, which provide the same functions.

pub(crate) mod eligible;
pub(crate) mod unpack;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as sys;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;

use std::{
    fs::{self, File},
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const TEMP_PREFIX: &str = ".buildshed-compress-";

/// How far back a repeat is found, as a power of two: the most that `zstd -d` and
/// other decoders accept without an option.
const WINDOW_LOG: u32 = 27;

/// Keep temporary files, archives, and keep markers outside the compression plan.
pub(crate) fn reserved(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zst"))
        || path
            .file_name()
            .is_some_and(|name| name == crate::protection::KEEP_MARKER)
        || temporary(path)
}

/// Whether `path` is named like a file that an interrupted run left behind.
pub(crate) fn temporary(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(TEMP_PREFIX.as_bytes()))
}

/// The archive path for `path`: its full name plus `.zst`.
pub(crate) fn destination(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".zst");
    PathBuf::from(name)
}

/// Compress a regular file beside itself, removing it only after a verified,
/// collision-safe archive has been durably published.
///
/// Returns the archive's byte length, or `None` when the source stays because
/// that saves less than 5% or loses metadata. `validate` must confirm the source
/// is still eligible; it is called immediately before publication and before unlinking.
pub(crate) fn archive(
    path: &Path,
    level: u8,
    stamp: &eligible::Stamp,
    validate: impl Fn() -> crate::Result<()>,
) -> crate::Result<Option<u64>> {
    validate()?;
    let dest = destination(path);
    if crate::fs::present(&dest)? {
        return Err(format!("archive already exists: {dest:?}").into());
    }
    let parent = path.parent().ok_or("missing archive parent")?;
    let mut source = crate::fs::open_regular(path)?;
    let original = source.metadata()?;
    if original.len() != stamp.bytes {
        return Err("source length changed".into());
    }
    if !sys::matches_stamp(&source, &original, stamp)? {
        return Err("opened source changed since scan".into());
    }

    let mut compressed = NamedTempFile::with_prefix_in(TEMP_PREFIX, parent)?;
    if !sys::security_matches(&source, compressed.as_file())? {
        return Ok(None);
    }

    let mut encoder = zstd::stream::Encoder::new(compressed.as_file_mut(), i32::from(level))?;
    encoder.include_checksum(true)?;
    // Lets decoders show the size, and use no more memory than a small file needs.
    encoder.set_pledged_src_size(Some(original.len()))?;
    encoder.long_distance_matching(true)?;
    // Fewer samples than by default halve the extra time for nearly the same size.
    encoder.set_parameter(zstd::zstd_safe::CParameter::LdmHashRateLog(9))?;
    encoder.window_log(WINDOW_LOG)?;
    // Each thread buffers its own part of the file, so memory grows with them.
    encoder.multithread(rayon::current_num_threads().min(4) as u32)?;
    io::copy(&mut source, &mut encoder)?;
    encoder.finish()?;
    if !sys::copy_metadata(&source, compressed.as_file())? {
        return Ok(None);
    }

    let packed = compressed.as_file().metadata()?;
    // For less, it is not worth losing direct access to the file.
    if packed.len() > original.len() / 20 * 19 {
        return Ok(None);
    }
    if sys::allocated(compressed.as_file(), &packed)? >= sys::allocated(&source, &original)? {
        return Ok(None);
    }
    verify(&mut source, compressed.as_file_mut())?;
    compressed.as_file().sync_all()?;
    validate()?;
    let published = sys::publish(compressed, &dest)?;
    validate()?;
    // Do not discard the source if its verified archive was replaced during revalidation.
    let current = fs::symlink_metadata(&dest)?;
    if !current.is_file()
        || current.len() != packed.len()
        || current.modified()? != packed.modified()?
        || crate::fs::Identity::from_metadata(&current)
            != crate::fs::Identity::from_metadata(&published.metadata()?)
    {
        return Err(format!("published archive changed: {dest:?}").into());
    }
    let source_path_metadata = fs::symlink_metadata(path)?;
    if !source_path_metadata.is_file()
        || crate::fs::Identity::from_metadata(&source_path_metadata)
            != crate::fs::Identity::from_metadata(&original)
    {
        return Err(format!("source path changed before unlink: {path:?}").into());
    }
    if !sys::same_file(&published, &dest)?
        || !sys::same_file(&source, path)?
        || !sys::security_matches(&source, &published)?
    {
        return Err(format!("source or published archive changed: {dest:?}").into());
    }
    fs::remove_file(path)?;
    sys::sync_parent_dir(parent)?;
    Ok(Some(packed.len()))
}

/// The directory containing `path`, using `.` for a bare relative name.
fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn temp_prefix_is_reserved() {
        assert!(reserved(Path::new(".buildshed-compress-temp")));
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
