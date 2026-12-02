//! Handle-based Windows eligibility checks.

use std::{
    fs::File,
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

#[path = "windows_publish.rs"]
mod publish;
#[path = "windows_security.rs"]
mod security;

pub(super) use publish::publish;
pub(super) use security::security_matches;

pub(super) fn open_source(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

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

pub(super) fn read_stamp(path: &Path) -> io::Result<Option<super::eligible::Stamp>> {
    let file = open_source(path)?;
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
    Ok(Some(stamp(handle, standard, basic)?))
}

pub(super) fn matches_stamp(file: &File, stamp: &super::eligible::Stamp) -> io::Result<bool> {
    let handle = file.as_raw_handle().cast();
    Ok(&self::stamp(
        handle,
        info(handle, FileStandardInfo)?,
        info(handle, FileBasicInfo)?,
    )? == stamp)
}

fn stamp(
    handle: HANDLE,
    standard: FILE_STANDARD_INFO,
    basic: FILE_BASIC_INFO,
) -> io::Result<super::eligible::Stamp> {
    let id: FILE_ID_INFO = info(handle, FileIdInfo)?;
    Ok(super::eligible::Stamp {
        identity: (id.VolumeSerialNumber, id.FileId.Identifier),
        bytes: standard.EndOfFile.max(0) as u64,
        modified: basic.LastWriteTime,
        changed: basic.ChangeTime,
    })
}

pub(super) fn allocated(file: &File) -> io::Result<u64> {
    let standard: FILE_STANDARD_INFO = info(file.as_raw_handle().cast(), FileStandardInfo)?;
    Ok(standard.AllocationSize.max(0) as u64)
}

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
