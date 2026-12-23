//! Unix (macOS and Linux) implementations of the compression platform functions.
//!
//! Eligibility conservatively excludes programs, macOS ACLs and file flags, files not
//! owned by the current user, special permission bits, sparse files, and
//! multiply-linked files. [`copy_metadata`] carries permissions, the modification
//! time and extended attributes. ACLs other than macOS extended ACLs and those
//! that Linux lists as `system.*` attributes are not inspected.

use super::eligible::Stamp;
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString},
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::Path,
};
use tempfile::NamedTempFile;

/// File identity: `(device, inode)`.
pub(super) type FileId = (u64, u64);
/// A change time: `(seconds, nanoseconds)`.
pub(super) type Time = (i64, i64);

/// Reject links, programs, sparse or protected files, and metadata an archive cannot carry.
pub(super) fn eligible_stamp(path: &Path) -> io::Result<Option<Stamp>> {
    let meta = fs::symlink_metadata(path)?;
    // SAFETY: geteuid has no preconditions.
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o7000 != 0
        || meta.blocks().saturating_mul(512) < meta.len()
    {
        return Ok(None);
    }
    #[cfg(target_os = "macos")]
    if std::os::macos::fs::MetadataExt::st_flags(&meta) != 0 {
        return Ok(None);
    }
    let file = crate::fs::open_regular(path)?;
    if has_acl(&file)? || meta.mode() & 0o111 != 0 && is_program(&file)? {
        return Ok(None);
    }
    xattrs(&file)?;
    snapshot(&meta).map(Some)
}

/// Whether a file with an executable bit is a program (ELF, Mach-O, PE or a script),
/// not data that got the bit from an archive or another filesystem.
fn is_program(file: &File) -> io::Result<bool> {
    let mut start = Vec::new();
    file.take(4).read_to_end(&mut start)?;
    Ok(matches!(
        start[..],
        [b'#', b'!', ..]
            | [b'M', b'Z', ..]
            | [0x7f, b'E', b'L', b'F']
            | [0xfe, 0xed, 0xfa, 0xce | 0xcf]
            | [0xce | 0xcf, 0xfa, 0xed, 0xfe]
            | [0xca, 0xfe, 0xba, 0xbe | 0xbf]
    ))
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

/// Give `to` the extended attributes, modification time, group and permissions of
/// `from`. If the group cannot be set, its permissions are dropped rather than
/// granted to another. Returns whether `to` now has everything but the group.
pub(super) fn copy_metadata(from: &File, to: &File) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    // Before the permissions: a read-only file accepts no attributes.
    let attributes = copy_xattrs(from, to).unwrap_or(false);
    let metadata = from.metadata()?;
    let mut mode = metadata.mode() & 0o777;
    if to.metadata()?.gid() != metadata.gid()
        && std::os::unix::fs::fchown(to, None, Some(metadata.gid())).is_err()
    {
        mode &= !0o070;
    }
    to.set_permissions(fs::Permissions::from_mode(mode))?;
    to.set_modified(metadata.modified()?)?;
    let copied = to.metadata()?;
    Ok(attributes
        && copied.mode() == metadata.mode()
        && copied.modified()? == metadata.modified()?)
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

/// Publish a flushed sibling temporary file at `dest` without replacing any
/// existing path, returning a handle to the file published. Durable only after
/// [`sync_parent_dir`].
pub(super) fn publish(temp: NamedTempFile, dest: &Path) -> io::Result<File> {
    temp.persist_noclobber(dest).map_err(|error| error.error)
}

/// Rename a file. Durable only after [`sync_parent_dir`].
pub(super) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

/// Write the bytes of `file` to the device, before anything that is written later.
/// They are durable once [`sync_parent_dir`] returns, like the name of the file.
#[cfg(target_vendor = "apple")]
pub(super) fn sync_before_publishing(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: the descriptor is open for the whole call.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } == 0 {
        return Ok(());
    }
    // Not every filesystem has barriers.
    file.sync_all()
}

/// Make the bytes of `file` durable.
#[cfg(not(target_vendor = "apple"))]
pub(super) fn sync_before_publishing(file: &File) -> io::Result<()> {
    file.sync_all()
}

/// Persist the names in a directory; propagate directory-open and sync errors.
pub(super) fn sync_parent_dir(parent: &Path) -> io::Result<()> {
    File::open(parent)?.sync_all()
}

/// Give `to` the extended attributes of `from`. Returns whether they are now the same.
fn copy_xattrs(from: &File, to: &File) -> io::Result<bool> {
    let (wanted, existing) = (xattrs(from)?, xattrs(to)?);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    for (name, value) in &wanted {
        if existing.get(name) != Some(value) {
            // The comparison below tells, also where the system ignores the change.
            let _ = rustix::fs::fsetxattr(to, name, value, rustix::fs::XattrFlags::empty());
        }
    }
    Ok(xattrs(to)? == wanted)
}

/// The extended attributes of an open file; an error if one of them is an ACL.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn xattrs(file: &File) -> io::Result<BTreeMap<CString, Vec<u8>>> {
    use rustix::fs::{fgetxattr, fgetxattr_query, flistxattr, flistxattr_query};
    let mut names = vec![0; flistxattr_query(file)?];
    let length = flistxattr(file, &mut names[..])?;
    names.truncate(length);
    let mut found = BTreeMap::new();
    for name in names.split_inclusive(|&byte| byte == 0) {
        let name = CStr::from_bytes_with_nul(name).map_err(io::Error::other)?;
        // Darwin records there which program created a file, and ignores other writes.
        if name == c"com.apple.provenance" {
            continue;
        }
        if name.to_bytes().starts_with(b"system.") {
            return Err(io::Error::other("the file has an ACL"));
        }
        let mut value = vec![0; fgetxattr_query(file, name)?];
        let length = fgetxattr(file, name, &mut value[..])?;
        value.truncate(length);
        found.insert(name.to_owned(), value);
    }
    Ok(found)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn xattrs(_: &File) -> io::Result<BTreeMap<CString, Vec<u8>>> {
    Err(io::ErrorKind::Unsupported.into())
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

    #[test]
    fn an_executable_bit_excludes_programs_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        for (start, program) in [
            (&b"#!/bin/sh\n"[..], true),
            (b"MZ\x90\0", true),
            (b"\x7fELF\x02", true),
            (b"\xcf\xfa\xed\xfe\x0c", true),
            (b"\xca\xfe\xba\xbe\0", true),
            (b"1,2,3\n", false),
            (b"#", false),
        ] {
            fs::write(&path, start).unwrap();
            for (mode, eligible) in [(0o755, !program), (0o644, true)] {
                fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
                let stamp = Stamp::read(&path).unwrap();
                assert_eq!(stamp.is_some(), eligible, "{start:?} {mode:o}");
            }
        }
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
}
