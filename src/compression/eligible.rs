//! Conservative Unix file eligibility checks for compression.
//!
//! Excludes files whose metadata may be semantically significant: xattrs
//! (including macOS resource forks), extended macOS ACLs,
//! executables, read-only files, files not owned by the current user, special
//! permission bits, sparse files, and multiply-linked files. macOS
//! `com.apple.provenance` is allowed only when the caller verifies it on the
//! archive with [`provenance_matches`]. ACLs other than macOS extended ACLs
//! (or ACLs represented as xattrs) are not inspected. Windows checks use the
//! opened source handle and conservatively reject metadata that cannot round-trip.

#[cfg(unix)]
use std::fs;
use std::{io, path::Path};

/// Identity, length, and nanosecond change times captured at discovery.
#[derive(Debug, PartialEq)]
pub(crate) struct Stamp {
    #[cfg(unix)]
    identity: (u64, u64),
    #[cfg(windows)]
    pub(super) identity: (u64, [u8; 16]),
    pub(crate) bytes: u64,
    #[cfg(unix)]
    modified: (i64, i64),
    #[cfg(windows)]
    pub(super) modified: i64,
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(windows)]
    pub(super) changed: i64,
}

impl Stamp {
    /// Reject links, executables, sparse or protected files, and metadata a byte stream cannot carry.
    #[cfg(unix)]
    pub(crate) fn read(path: &Path) -> io::Result<Option<Self>> {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::symlink_metadata(path)?;
        // SAFETY: geteuid has no preconditions.
        if !meta.is_file()
            || meta.nlink() != 1
            || meta.uid() != unsafe { libc::geteuid() }
            || meta.mode() & 0o7111 != 0
            || meta.mode() & 0o200 == 0
            || meta.blocks().saturating_mul(512) < meta.len()
        {
            return Ok(None);
        }
        #[cfg(target_os = "macos")]
        {
            use std::os::macos::fs::MetadataExt as MacMetadataExt;
            if meta.st_flags() != 0 || has_extended_acl(path)? {
                return Ok(None);
            }
        }
        if has_unsafe_xattrs(path)? {
            return Ok(None);
        }
        Ok(Some(Self::snapshot(&meta)))
    }

    /// Capture the same identity fields from a path lookup or an open descriptor.
    #[cfg(unix)]
    pub(super) fn snapshot(meta: &fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            identity: (meta.dev(), meta.ino()),
            bytes: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }

    #[cfg(windows)]
    pub(crate) fn read(path: &Path) -> io::Result<Option<Self>> {
        // Filesystem/API/sharing failures make only this file ineligible; during
        // revalidation, None differs from the original stamp and prevents removal.
        Ok(super::windows::read_stamp(path).unwrap_or(None))
    }

    #[cfg(not(any(unix, windows)))]
    pub(crate) fn read(_: &Path) -> io::Result<Option<Self>> {
        Ok(None)
    }
}

/// Query extended attributes without following symlinks. Any Linux xattr is a blocker.
#[cfg(target_os = "linux")]
fn has_unsafe_xattrs(path: &Path) -> io::Result<bool> {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    // SAFETY: null output buffer requests only the size of the list.
    let size = unsafe { libc::llistxattr(path.as_ptr(), std::ptr::null_mut(), 0) };
    if size < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(size != 0)
}

/// Darwin also attaches process provenance to newly created files. Permit that name only.
#[cfg(target_os = "macos")]
fn has_unsafe_xattrs(path: &Path) -> io::Result<bool> {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    // One permitted name plus terminator; ERANGE proves other names are present.
    let allowed = b"com.apple.provenance\0";
    let mut names = [0; b"com.apple.provenance\0".len()];
    // SAFETY: the buffer is writable for names.len() bytes.
    let count = unsafe {
        libc::listxattr(
            path.as_ptr(),
            names.as_mut_ptr().cast(),
            names.len(),
            libc::XATTR_NOFOLLOW,
        )
    };
    if count < 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ERANGE) {
            return Ok(true);
        }
        return Err(err);
    }
    Ok(count != 0 && &names[..count as usize] != allowed)
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn has_unsafe_xattrs(_: &Path) -> io::Result<bool> {
    Ok(true)
}

/// Ask Darwin whether the file carries an extended ACL, without copying it.
#[cfg(target_os = "macos")]
fn has_extended_acl(path: &Path) -> io::Result<bool> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    unsafe extern "C" {
        fn copyfile(
            from: *const libc::c_char,
            to: *const libc::c_char,
            state: *mut libc::c_void,
            flags: u32,
        ) -> libc::c_int;
    }
    let path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))?;
    const COPYFILE_ACL: u32 = 1 << 0;
    const COPYFILE_CHECK: u32 = 1 << 16;
    const COPYFILE_NOFOLLOW_SRC: u32 = 1 << 18;
    // Darwin COPYFILE_CHECK returns metadata flags present without copying.
    // SAFETY: valid source path, null destination/state required for CHECK.
    let result = unsafe {
        copyfile(
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            COPYFILE_CHECK | COPYFILE_ACL | COPYFILE_NOFOLLOW_SRC,
        )
    };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(result as u32 & COPYFILE_ACL != 0)
}

/// Check that the archive has exactly the same OS-assigned provenance as source.
/// Non-macOS platforms have no provenance policy here.
#[cfg(not(target_os = "macos"))]
pub(crate) fn provenance_matches(_source: &Path, _archive: &Path) -> io::Result<bool> {
    Ok(true)
}

#[cfg(target_os = "macos")]
pub(crate) fn provenance_matches(source: &Path, archive: &Path) -> io::Result<bool> {
    fn provenance(path: &Path) -> io::Result<Option<Vec<u8>>> {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))?;
        let name = c"com.apple.provenance";
        // SAFETY: path/name are NUL-terminated; null buffer queries value size.
        let size = unsafe {
            libc::getxattr(
                path.as_ptr(),
                name.as_ptr(),
                std::ptr::null_mut(),
                0,
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if size < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ENOATTR) {
                return Ok(None);
            }
            return Err(error);
        }
        let mut value = vec![0_u8; size as usize];
        // SAFETY: value has the queried capacity and path/name are valid.
        let actual = unsafe {
            libc::getxattr(
                path.as_ptr(),
                name.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if actual < 0 {
            return Err(io::Error::last_os_error());
        }
        value.truncate(actual as usize);
        Ok(Some(value))
    }
    Ok(provenance(source)? == provenance(archive)?)
}

#[cfg(all(test, unix))]
mod tests {
    use super::Stamp;
    use std::fs;

    #[test]
    fn rejects_hard_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, "payload").unwrap();
        fs::hard_link(&path, dir.path().join("alias")).unwrap();
        assert!(Stamp::read(&path).unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_sparse_files() {
        use std::{fs::File, io::Seek, io::SeekFrom, io::Write};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sparse");
        let file = File::create(&path).unwrap();
        file.set_len(1024 * 1024).unwrap();
        file.sync_all().unwrap();
        let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(SeekFrom::Start(1024 * 1024 - 1)).unwrap();
        file.write_all(&[1]).unwrap();
        assert!(Stamp::read(&path).unwrap().is_none());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn rejects_files_with_xattrs_when_supported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, "payload").unwrap();
        if set_xattr(&path).is_ok() {
            assert!(Stamp::read(&path).unwrap().is_none());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ordinary_file_is_eligible_and_provenance_matches_itself() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ordinary");
        fs::write(&path, "payload").unwrap();
        assert!(Stamp::read(&path).unwrap().is_some());
        assert!(super::provenance_matches(&path, &path).unwrap());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rejects_real_extended_acl() {
        use std::process::Command;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("acl-file");
        fs::write(&path, "payload").unwrap();
        let output = Command::new("/bin/chmod")
            .arg("+a")
            .arg("everyone deny write")
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "chmod +a failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(Stamp::read(&path).unwrap().is_none());
    }

    #[cfg(target_os = "linux")]
    fn set_xattr(path: &std::path::Path) -> std::io::Result<()> {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let path = CString::new(path.as_os_str().as_bytes()).unwrap();
        let name = c"user.test";
        // SAFETY: valid path/name and one-byte value pointers.
        if unsafe { libc::setxattr(path.as_ptr(), name.as_ptr(), b"x".as_ptr().cast(), 1, 0) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn set_xattr(path: &std::path::Path) -> std::io::Result<()> {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let path = CString::new(path.as_os_str().as_bytes()).unwrap();
        let name = c"user.test";
        // SAFETY: valid path/name and one-byte value pointers.
        if unsafe { libc::setxattr(path.as_ptr(), name.as_ptr(), b"x".as_ptr().cast(), 1, 0, 0) }
            < 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::Stamp;
    use std::fs;

    #[test]
    fn ordinary_file_has_stable_handle_stamp_and_is_allocated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ordinary.bin");
        fs::write(&path, b"ordinary payload").unwrap();
        let stamp = Stamp::read(&path).unwrap().expect("ordinary NTFS file");
        let file = super::super::windows::open_source(&path).unwrap();
        assert!(super::super::windows::matches_stamp(&file, &stamp).unwrap());
        assert!(super::super::windows::allocated(&file).unwrap() > 0);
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
