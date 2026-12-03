//! File inspection shared by recognition, scanning and archive operations.
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

/// Count a dangling symlink as present; propagate lookup errors other than `NotFound`.
pub(crate) fn present(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Refuse links at the final component and non-regular input on supported platforms.
/// Callers that need a trusted route must check ancestor components separately.
pub(crate) fn open_regular(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?
    };
    #[cfg(windows)]
    let file = open_reparse_point(path)?;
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

/// Open the final component itself for Windows handle-based eligibility inspection.
#[cfg(windows)]
pub(crate) fn open_reparse_point(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ,
    };
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// Read a complete metadata file only if it fits the budget and its length stays stable.
pub(crate) fn read_regular(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = open_regular(path).ok()?;
    let length = file.metadata().ok()?.len();
    if length > limit {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(length).ok()?);
    file.take(length.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 == length).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_evidence_is_never_truncated_to_fit() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("manifest");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(read_regular(&path, 3).as_deref(), Some(&b"abc"[..]));
        assert!(read_regular(&path, 2).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn linked_evidence_is_present_but_not_readable_as_a_regular_file() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("manifest");
        let link = root.path().join("link");
        std::fs::write(&target, b"abc").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(read_regular(&link, 3).is_none());
        std::fs::remove_file(target).unwrap();
        assert!(present(&link).unwrap());
    }
}
