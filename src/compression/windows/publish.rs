//! Windows-specific no-replace publication for a sibling temporary file.
//!
//! The rename is atomic and write-through, but Windows does not offer a portable
//! directory-handle flush equivalent to Unix `fsync` here. Durability therefore
//! relies on `MOVEFILE_WRITE_THROUGH`; network filesystems may provide weaker
//! guarantees. Cross-volume moves and replacement are deliberately unsupported.

use std::{fs::File, io, os::windows::ffi::OsStrExt, path::Path};
use tempfile::NamedTempFile;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_TEMPORARY, MOVEFILE_REPLACE_EXISTING,
    MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileAttributesW,
};

/// Encodes `path` as a NUL-terminated UTF-16 string for Win32 calls.
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut value: Vec<u16> = path.as_os_str().encode_wide().collect();
    if value.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains NUL",
        ));
    }
    value.push(0);
    Ok(value)
}

/// Rename `from` to `to` on the same volume, durably.
pub(in crate::compression) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from)?, wide(to)?);
    let flags = MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH;
    // SAFETY: both paths are NUL-terminated UTF-16.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Publish `temp` at `dest` without replacement and return the still-open
/// handle to the exact file moved. `temp` must be a named tempfile on the same
/// volume as `dest` (normally the same directory).
pub(in crate::compression) fn publish(temp: NamedTempFile, dest: &Path) -> io::Result<File> {
    let temp_parent = temp
        .path()
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "temp file has no parent"))?
        .canonicalize()?;
    let dest_parent = dest
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "destination has no parent"))?
        .canonicalize()?;
    if temp_parent != dest_parent {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "destination must be a sibling of the temporary file",
        ));
    }

    let source_name = temp
        .path()
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "temp file has no name"))?;
    let dest_name = dest
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "destination has no name"))?;
    // canonicalize() supplies absolute extended-length parents on Windows;
    // joining the validated leaf names avoids manually rewriting UNC paths.
    let source = temp_parent.join(source_name);
    let destination = dest_parent.join(dest_name);
    let source_w = wide(&source)?;
    let destination_w = wide(&destination)?;

    // tempfile's Windows named-file implementation uses FILE_ATTRIBUTE_TEMPORARY,
    // not DELETE_ON_CLOSE. Clear that hint before publication, restoring it if
    // MoveFileExW fails so NamedTempFile's normal drop cleanup remains intact.
    // SAFETY: NUL-terminated UTF-16 paths; constants are valid Win32 attributes.
    if unsafe { SetFileAttributesW(source_w.as_ptr(), FILE_ATTRIBUTE_NORMAL) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Omitting MOVEFILE_REPLACE_EXISTING makes a collision fail atomically.
    // SAFETY: both paths are valid UTF-16 and the flags request a same-volume,
    // write-through rename only.
    if unsafe {
        MoveFileExW(
            source_w.as_ptr(),
            destination_w.as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        // Best effort: preserve normal tempfile cleanup after a failed rename.
        // SAFETY: path remains the original temp path.
        unsafe {
            SetFileAttributesW(source_w.as_ptr(), FILE_ATTRIBUTE_TEMPORARY);
        }
        return Err(error);
    }

    // Disarm TempPath immediately after success. Do not remove the old name:
    // another process could already have reused it, and the handle is the
    // authoritative reference to the file that was actually moved.
    let (file, mut path) = temp.into_parts();
    path.disable_cleanup(true);
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::publish;
    use std::{fs, io::Write};

    #[test]
    fn collision_preserves_destination_and_temp_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("archive.zst");
        fs::write(&dest, b"existing").unwrap();
        let mut temp = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        temp.write_all(b"new").unwrap();
        let temp_path = temp.path().to_owned();

        assert!(publish(temp, &dest).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"existing");
        assert!(!temp_path.exists());
    }

    #[test]
    fn success_returns_handle_to_published_file() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("archive.zst");
        let mut temp = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        temp.write_all(b"payload").unwrap();
        let file = publish(temp, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"payload");
        assert_eq!(file.metadata().unwrap().len(), 7);
    }
}
