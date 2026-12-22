//! Unix (macOS and Linux) implementations of the compression platform functions.
//!
//! Eligibility conservatively excludes files whose metadata may be semantically
//! significant: xattrs (including macOS resource forks), extended macOS ACLs,
//! executables, read-only files, files not owned by the current user, special
//! permission bits, sparse files, and multiply-linked files. macOS
//! `com.apple.provenance` is allowed only when the caller verifies it on the
//! archive with [`provenance_matches`]. ACLs other than macOS extended ACLs
//! (or ACLs represented as xattrs) are not inspected.

use super::eligible::Stamp;
use std::{
    fs::{self, File},
    io,
    os::unix::fs::MetadataExt,
    path::Path,
};
use tempfile::NamedTempFile;

/// File identity: `(device, inode)`.
pub(super) type FileId = (u64, u64);
/// A change time: `(seconds, nanoseconds)`.
pub(super) type Time = (i64, i64);

/// Reject links, executables, sparse or protected files, and metadata a byte stream cannot carry.
pub(super) fn eligible_stamp(path: &Path) -> io::Result<Option<Stamp>> {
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
        if meta.st_flags() != 0 || has_acl(&crate::fs::open_regular(path)?)? {
            return Ok(None);
        }
    }
    if has_unsafe_xattrs(path)? {
        return Ok(None);
    }
    snapshot(&meta).map(Some)
}

/// Capture the same identity fields from a path lookup or an open descriptor.
fn snapshot(meta: &fs::Metadata) -> io::Result<Stamp> {
    Ok(Stamp {
        identity: (meta.dev(), meta.ino()),
        bytes: meta.len(),
        modified: meta.modified()?,
        changed: (meta.ctime(), meta.ctime_nsec()),
    })
}

/// Compare the scan-time stamp with metadata already read from the opened source.
pub(super) fn matches_stamp(_: &File, opened: &fs::Metadata, stamp: &Stamp) -> io::Result<bool> {
    Ok(&snapshot(opened)? == stamp)
}

/// Give `to` the modification time, group and permissions of `from`. If the
/// group cannot be set, its permissions are dropped rather than granted to another.
pub(super) fn copy_metadata(from: &File, to: &File) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let metadata = from.metadata()?;
    let mut mode = metadata.mode() & 0o777;
    if to.metadata()?.gid() != metadata.gid()
        && std::os::unix::fs::fchown(to, None, Some(metadata.gid())).is_err()
    {
        mode &= !0o070;
    }
    to.set_permissions(fs::Permissions::from_mode(mode))?;
    to.set_modified(metadata.modified()?)
}

/// Allocated size in 512-byte blocks, from metadata already read for the file.
pub(super) fn allocated(_: &File, metadata: &fs::Metadata) -> io::Result<u64> {
    Ok(metadata.blocks())
}

/// The source never has an ACL ([`eligible_stamp`]), but a new file may inherit
/// one from its directory, which lets others read it whatever its mode says.
pub(super) fn security_matches(_: &File, new: &File) -> io::Result<bool> {
    Ok(!has_acl(new)?)
}

/// Unix already compares device and inode through `crate::fs::Identity`.
pub(super) fn same_file(_: &File, _: &Path) -> io::Result<bool> {
    Ok(true)
}

/// Durably publish a flushed sibling temporary file at `dest` without
/// replacing any existing path, returning a handle to the file published.
pub(super) fn publish(temp: NamedTempFile, dest: &Path) -> io::Result<File> {
    let published = temp.persist_noclobber(dest).map_err(|error| error.error)?;
    sync_parent_dir(super::parent_dir(dest))?;
    Ok(published)
}

/// Persist publication before unlinking the original; propagate directory-open and sync errors.
pub(super) fn sync_parent_dir(parent: &Path) -> io::Result<()> {
    File::open(parent)?.sync_all()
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

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn has_unsafe_xattrs(_: &Path) -> io::Result<bool> {
    Ok(true)
}

/// Whether an open file has an ACL that grants or denies more than its mode.
#[cfg(target_os = "macos")]
fn has_acl(file: &File) -> io::Result<bool> {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn acl_get_fd(fd: libc::c_int) -> *mut libc::c_void;
        fn acl_free(acl: *mut libc::c_void) -> libc::c_int;
    }
    // SAFETY: the descriptor is open for the whole call.
    let acl = unsafe { acl_get_fd(file.as_raw_fd()) };
    if acl.is_null() {
        let error = io::Error::last_os_error();
        // Darwin's answer for a file without one.
        return match error.raw_os_error() {
            Some(libc::ENOENT) => Ok(false),
            _ => Err(error),
        };
    }
    // SAFETY: acl_get_fd allocated it, and nothing else refers to it.
    unsafe { acl_free(acl) };
    Ok(true)
}

/// Whether an open file has an ACL that grants or denies more than its mode.
#[cfg(target_os = "linux")]
fn has_acl(file: &File) -> io::Result<bool> {
    use rustix::io::Errno;
    // Its size does not matter, so any that exceeds the buffer will do.
    match rustix::fs::fgetxattr(file, c"system.posix_acl_access", &mut [0_u8; 1]) {
        Ok(_) | Err(Errno::RANGE) => Ok(true),
        Err(Errno::NODATA | Errno::NOTSUP) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn has_acl(_: &File) -> io::Result<bool> {
    Ok(false)
}

/// Check that the archive has exactly the same OS-assigned provenance as source.
/// Non-macOS platforms have no provenance policy here.
#[cfg(not(target_os = "macos"))]
pub(super) fn provenance_matches(_source: &Path, _archive: &Path) -> io::Result<bool> {
    Ok(true)
}

#[cfg(target_os = "macos")]
pub(super) fn provenance_matches(source: &Path, archive: &Path) -> io::Result<bool> {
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

#[cfg(test)]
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

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_new_file_that_inherits_an_acl_does_not_match_its_source() {
        let dir = tempfile::tempdir().unwrap();
        let inherits = || {
            let file = tempfile::tempfile_in(dir.path()).unwrap();
            !super::security_matches(&file, &file).unwrap()
        };
        assert!(!inherits());
        #[cfg(target_os = "macos")]
        let set = std::process::Command::new("/bin/chmod")
            .args(["+a", "everyone allow read,file_inherit"])
            .arg(dir.path())
            .status()
            .unwrap()
            .success();
        // Version 2, then (tag, permissions, id) of the owner, user 1, the
        // group, the mask and others.
        #[cfg(target_os = "linux")]
        let set = {
            let mut acl = 2_u32.to_le_bytes().to_vec();
            for (tag, id) in [(1, !0), (2, 1), (4, !0), (16, !0), (32, !0_u32)] {
                acl.extend([tag, 0, 4, 0]);
                acl.extend(id.to_le_bytes());
            }
            let flags = rustix::fs::XattrFlags::empty();
            rustix::fs::setxattr(dir.path(), "system.posix_acl_default", &acl, flags).is_ok()
        };
        // Not every Linux filesystem has ACLs.
        assert!(inherits() || cfg!(target_os = "linux") && !set);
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
