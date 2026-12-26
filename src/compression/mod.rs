//! Safe, optional zstd archiving for individual files.
//!
//! An archive `NAME.zst` replaces its source in three steps, so that several files
//! can share the slow parts: [`pack`] runs in parallel, and one sync of a directory
//! covers all its files.
//!
//! ```text
//! pack     open source, match scan stamp ─▶ samples hardly shrink? ▶ keep source
//!                                                   ▼
//!          compress into a sibling temp file
//!                                                   │ under 5% saved, metadata lost? ▶ keep source
//!                                                   ▼
//!          verify: decode and compare every byte with the open source, then fsync
//!
//! publish  caller validates ─▶ archive unchanged since then ─▶ rename without
//!          replacing anything ─▶ caller syncs directory
//!
//! finish   caller validates ─▶ archive and source paths still name the files we
//!          hold open ─▶ unlink source ─▶ caller syncs directory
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

use rayon::prelude::*;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const TEMP_PREFIX: &str = ".buildshed-compress-";

/// How far back a repeat is found, as a power of two: the most that `zstd -d` and
/// other decoders accept without an option.
const WINDOW_LOG: u32 = 27;

/// How many samples of how many bytes tell whether a file is worth compressing.
const SAMPLES: u64 = 64;
const SAMPLE: usize = 16 * 1024;

/// Reads and writes of this size take the fewest instructions; [`io::copy`] uses 8 KiB.
const BUFFER: usize = 128 * 1024;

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

/// A verified, durable archive that still has a temporary name.
pub(crate) struct Packed {
    path: PathBuf,
    source: File,
    original: fs::Metadata,
    archive: NamedTempFile,
    /// Read before the archive was verified, so that any later change shows.
    packed: fs::Metadata,
}

/// An archive that has its name, beside its source.
pub(crate) struct Published {
    pub(crate) path: PathBuf,
    source: File,
    original: fs::Metadata,
    archive: File,
    packed: fs::Metadata,
}

/// Compress a regular file into a temporary file beside it, and verify that.
///
/// Returns `None` when the source stays because that saves less than 5% or loses
/// metadata.
pub(crate) fn pack(
    path: &Path,
    level: u8,
    stamp: &eligible::Stamp,
) -> crate::Result<Option<Packed>> {
    let mut source = crate::fs::open_regular(path)?;
    let original = source.metadata()?;
    if original.len() != stamp.bytes {
        return Err("source length changed".into());
    }
    if !sys::matches_stamp(&source, &original, stamp)? {
        return Err("opened source changed since scan".into());
    }
    if incompressible(&mut source, original.len())? {
        return Ok(None);
    }

    let mut compressed = NamedTempFile::with_prefix_in(TEMP_PREFIX, parent_dir(path))?;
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
    io::copy(&mut BufReader::with_capacity(BUFFER, &source), &mut encoder)?;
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
    sys::sync_before_publishing(compressed.as_file())?;
    Ok(Some(Packed {
        path: path.to_owned(),
        source,
        original,
        archive: compressed,
        packed,
    }))
}

/// Whether evenly spaced samples of `file` hardly shrink, so that compressing all of
/// it would write a copy for nothing, as with media and packed archives. Data that
/// does compress shows in the first sample. Not noticed: distant repeats of packed data.
fn incompressible(file: &mut File, length: u64) -> io::Result<bool> {
    if length < SAMPLES * SAMPLE as u64 {
        return Ok(false);
    }
    let (mut sample, mut saved) = (vec![0; SAMPLE], 0);
    let mut compressor = zstd::bulk::Compressor::new(1)?;
    for i in 0..SAMPLES {
        file.seek(SeekFrom::Start(
            (length - SAMPLE as u64) / (SAMPLES - 1) * i,
        ))?;
        file.read_exact(&mut sample)?;
        saved += SAMPLE.saturating_sub(compressor.compress(&sample)?.len());
        if saved > SAMPLES as usize * SAMPLE / 200 {
            file.rewind()?;
            return Ok(false);
        }
    }
    Ok(true)
}

impl Packed {
    /// Give the archive its name, without replacing anything. Not durable before
    /// [`sync_dirs`]. The caller must have confirmed that the source is still eligible.
    pub(crate) fn publish(self) -> crate::Result<Published> {
        let (temp, file) = (self.archive.path(), self.archive.as_file());
        if !unchanged(temp, file, &self.packed)? {
            return Err(format!("archive changed before it got its name: {temp:?}").into());
        }
        Ok(Published {
            archive: sys::publish(self.archive, &destination(&self.path))?,
            path: self.path,
            source: self.source,
            original: self.original,
            packed: self.packed,
        })
    }
}

impl Published {
    /// Remove the source and return the archive's byte length. The caller must have
    /// called [`sync_dirs`] and confirmed again that the source is still eligible.
    pub(crate) fn finish(&self) -> crate::Result<u64> {
        let (path, dest) = (&self.path, destination(&self.path));
        // Do not discard the source if its verified archive was replaced meanwhile.
        if !unchanged(&dest, &self.archive, &self.packed)? {
            return Err(format!("published archive changed: {dest:?}").into());
        }
        let source_path_metadata = fs::symlink_metadata(path)?;
        if !source_path_metadata.is_file()
            || crate::fs::Identity::from_metadata(&source_path_metadata)
                != crate::fs::Identity::from_metadata(&self.original)
        {
            return Err(format!("source path changed before unlink: {path:?}").into());
        }
        if !sys::same_file(&self.archive, &dest)?
            || !sys::same_file(&self.source, path)?
            || !sys::security_matches(&self.source, &self.archive)?
        {
            return Err(format!("source or published archive changed: {dest:?}").into());
        }
        fs::remove_file(path)?;
        Ok(self.packed.len())
    }
}

/// Whether `path` still names the open `archive`, as it was when `packed` was read.
fn unchanged(path: &Path, archive: &File, packed: &fs::Metadata) -> io::Result<bool> {
    let current = fs::symlink_metadata(path)?;
    Ok(current.is_file()
        && current.len() == packed.len()
        && current.modified()? == packed.modified()?
        && crate::fs::Identity::from_metadata(&current)
            == crate::fs::Identity::from_metadata(&archive.metadata()?))
}

/// Rename a file, whose new name is durable after [`sync_dirs`].
pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    sys::rename(from, to)
}

/// Write `file` to the device before anything that is written later. It is durable once
/// any file or directory there is synced in full, as by [`sync_dirs`].
pub(crate) fn sync_before(file: &File) -> io::Result<()> {
    sys::sync_before_publishing(file)
}

/// Make the names of `files` durable, by syncing each of their directories once.
pub(crate) fn sync_dirs<'a>(files: impl Iterator<Item = &'a Path>) -> io::Result<()> {
    let dirs: BTreeSet<_> = files.map(parent_dir).collect();
    dirs.into_par_iter().try_for_each(sys::sync_parent_dir)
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
    let reader = BufReader::with_capacity(BUFFER, archive);
    let mut decoder = zstd::stream::read::Decoder::with_buffer(reader)?.single_frame();
    let (mut expected, mut actual) = (vec![0; BUFFER], vec![0; BUFFER]);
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
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    fn an_archive_damaged_after_its_verification_does_not_replace_its_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        fs::write(&path, vec![b'x'; 200_000]).unwrap();
        let stamp = eligible::Stamp::read(&path).unwrap().unwrap();
        let pack = || pack(&path, 3, &stamp).unwrap().unwrap();

        let packed = pack();
        packed.archive.as_file().set_len(9).unwrap();
        assert!(packed.publish().is_err());
        assert!(!destination(&path).exists());
        let published = pack().publish().unwrap();
        published.archive.set_len(9).unwrap();
        assert!(published.finish().is_err());
        assert!(path.exists());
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
