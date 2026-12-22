//! Windows implementations of the compression platform functions.
//!
//! Eligibility checks use the opened handle and conservatively reject metadata
//! that cannot round-trip.

use super::eligible::Stamp;
use std::{
    fs::{self, File},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_EA_INFORMATION, FileEaInformation, NtQueryInformationFile,
};
use windows_sys::Win32::{
    Foundation::{HANDLE, NTSTATUS},
    Storage::FileSystem::{
        FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_NORMAL, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileBasicInfo, FileIdInfo,
        FileStandardInfo, GetFileInformationByHandleEx,
    },
    System::IO::IO_STATUS_BLOCK,
};

mod publish;
mod security;

pub(super) use publish::publish;
pub(super) use security::security_matches;

/// File identity: `(volume serial number, 128-bit file ID)`.
pub(super) type FileId = (u64, [u8; 16]);
/// A change time in 100-nanosecond intervals.
pub(super) type Time = i64;

/// Reject executables, links, special attributes, extra streams and extended
/// attributes; otherwise capture the handle's stamp.
pub(super) fn eligible_stamp(path: &Path) -> io::Result<Option<Stamp>> {
    // Filesystem/API/sharing failures make only this file ineligible; during
    // revalidation, None differs from the original stamp and prevents removal.
    Ok(read_stamp(path).unwrap_or(None))
}

/// Windows has no provenance policy here.
pub(super) fn provenance_matches(_source: &Path, _archive: &Path) -> io::Result<bool> {
    Ok(true)
}

/// No portable directory sync on Windows; publication relies on write-through.
pub(super) fn sync_parent_dir(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Reads one fixed-size `GetFileInformationByHandleEx` structure.
fn info<T>(handle: HANDLE, class: FILE_INFO_BY_HANDLE_CLASS) -> io::Result<T> {
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            class,
            value.as_mut_ptr().cast(),
            std::mem::size_of::<T>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a successful call initialized the requested fixed-size structure.
    Ok(unsafe { value.assume_init() })
}

/// Require a single unnamed stream. A fixed buffer is sufficient to detect
/// extra streams; buffer/API failures are handled as ineligible by Stamp::read.
fn ordinary_stream_only(handle: HANDLE) -> io::Result<bool> {
    // FILE_STREAM_INFO has a 24-byte fixed header followed by a variable UTF-16 name.
    #[repr(C, align(8))]
    struct StreamBuffer([u8; 48]);
    let mut buffer = StreamBuffer([0; 48]);
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            windows_sys::Win32::Storage::FileSystem::FileStreamInfo,
            buffer.0.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let bytes = buffer.0;
    const DEFAULT_NAME: &[u8] = b":\0:\0$\0D\0A\0T\0A\0";
    Ok(bytes[..4] == [0; 4]
        && bytes[4..8] == (DEFAULT_NAME.len() as u32).to_le_bytes()
        && &bytes[24..24 + DEFAULT_NAME.len()] == DEFAULT_NAME)
}

/// Reports whether the file carries NTFS extended attributes.
fn has_extended_attributes(handle: HANDLE) -> io::Result<bool> {
    let mut result = FILE_EA_INFORMATION::default();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: both output structures are correctly initialized and writable.
    let status_code: NTSTATUS = unsafe {
        NtQueryInformationFile(
            handle,
            &mut status,
            (&mut result as *mut FILE_EA_INFORMATION).cast(),
            std::mem::size_of::<FILE_EA_INFORMATION>() as u32,
            FileEaInformation,
        )
    };
    if status_code != 0 {
        return Err(io::Error::from_raw_os_error(status_code));
    }
    if status.Information != std::mem::size_of::<FILE_EA_INFORMATION>() {
        return Err(io::Error::other(
            "incomplete extended attribute information",
        ));
    }
    Ok(result.EaSize != 0)
}

fn read_stamp(path: &Path) -> io::Result<Option<Stamp>> {
    let file = crate::fs::open_reparse_point(path)?;
    let handle = file.as_raw_handle().cast();
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    const EXECUTABLE_EXTENSIONS: &[&str] = &[
        "exe", "com", "bat", "cmd", "dll", "sys", "ps1", "psm1", "psd1", "msi", "msp", "scr",
        "cpl", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta",
    ];
    if EXECUTABLE_EXTENSIONS
        .iter()
        .any(|blocked| ext.eq_ignore_ascii_case(blocked))
    {
        return Ok(None);
    }
    let standard: FILE_STANDARD_INFO = info(handle, FileStandardInfo)?;
    let basic: FILE_BASIC_INFO = info(handle, FileBasicInfo)?;
    if standard.Directory
        || standard.DeletePending
        || standard.NumberOfLinks != 1
        || basic.FileAttributes & !(FILE_ATTRIBUTE_NORMAL | FILE_ATTRIBUTE_ARCHIVE) != 0
        || !ordinary_stream_only(handle)?
        || has_extended_attributes(handle)?
    {
        return Ok(None);
    }
    Ok(Some(stamp(&file, standard, basic)?))
}

/// Compare the scan-time stamp with one read afresh from the opened handle.
pub(super) fn matches_stamp(
    file: &File,
    _opened: &fs::Metadata,
    stamp: &Stamp,
) -> io::Result<bool> {
    let handle = file.as_raw_handle().cast();
    Ok(&self::stamp(
        file,
        info(handle, FileStandardInfo)?,
        info(handle, FileBasicInfo)?,
    )? == stamp)
}

fn stamp(file: &File, standard: FILE_STANDARD_INFO, basic: FILE_BASIC_INFO) -> io::Result<Stamp> {
    let id: FILE_ID_INFO = info(file.as_raw_handle().cast(), FileIdInfo)?;
    Ok(Stamp {
        identity: (id.VolumeSerialNumber, id.FileId.Identifier),
        bytes: standard.EndOfFile.max(0) as u64,
        modified: file.metadata()?.modified()?,
        changed: basic.ChangeTime,
    })
}

/// Give `to` the modification time of `from`; [`security_matches`] covers the rest.
pub(super) fn copy_metadata(from: &File, to: &File) -> io::Result<()> {
    to.set_modified(from.metadata()?.modified()?)
}

/// Allocated size in bytes, read from the handle.
pub(super) fn allocated(file: &File, _metadata: &fs::Metadata) -> io::Result<u64> {
    let standard: FILE_STANDARD_INFO = info(file.as_raw_handle().cast(), FileStandardInfo)?;
    Ok(standard.AllocationSize.max(0) as u64)
}

/// Reports whether `path` still names the file open as `file`.
pub(super) fn same_file(file: &File, path: &Path) -> io::Result<bool> {
    let other = File::options()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let id_a: FILE_ID_INFO = info(file.as_raw_handle().cast(), FileIdInfo)?;
    let id_b: FILE_ID_INFO = info(other.as_raw_handle().cast(), FileIdInfo)?;
    Ok(id_a.VolumeSerialNumber == id_b.VolumeSerialNumber
        && id_a.FileId.Identifier == id_b.FileId.Identifier)
}

#[cfg(test)]
mod tests {
    use super::Stamp;
    use std::fs;

    #[test]
    fn ordinary_file_has_stable_handle_stamp_and_is_allocated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ordinary.bin");
        fs::write(&path, b"ordinary payload").unwrap();
        let stamp = Stamp::read(&path).unwrap().expect("ordinary NTFS file");
        let file = crate::fs::open_regular(&path).unwrap();
        assert!(super::matches_stamp(&file, &file.metadata().unwrap(), &stamp).unwrap());
        assert!(super::allocated(&file, &file.metadata().unwrap()).unwrap() > 0);
    }

    #[test]
    fn rejects_executable_extensions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.EXE");
        fs::write(&path, b"not actually executable").unwrap();
        assert!(Stamp::read(&path).unwrap().is_none());
    }

    #[test]
    fn rejects_named_streams() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.bin");
        fs::write(&path, b"ordinary payload").unwrap();
        let zone = dir.path().join("payload.bin:Zone.Identifier");
        if fs::write(&zone, b"[ZoneTransfer]\nZoneId=3\n").is_ok() {
            assert!(Stamp::read(&path).unwrap().is_none());
        }
    }
}
