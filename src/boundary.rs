//! Check one parent-to-child edge without following links at the child.
//! Check every edge, including edges to files, before descending or deleting.
//! An error means the edge is unverified. These path-based checks require a
//! quiescent tree from validation through deletion.

use std::{io, path::Path};

pub(crate) enum EntryKind {
    /// A directory entry.
    Directory,
    /// A regular file and its logical size in bytes.
    File(u64),
    /// A symbolic link.
    Symlink,
    /// An entry that is neither a directory, regular file, nor symlink.
    Special,
}

/// Entry type and platform-specific filesystem identity.
pub(crate) struct EntryMetadata {
    pub(crate) kind: EntryKind,
    #[cfg(target_os = "linux")]
    mount: (u32, u32, u64),
    #[cfg(all(unix, not(target_os = "linux")))]
    device: u64,
    #[cfg(windows)]
    directory_reparse_point: bool,
}

impl EntryMetadata {
    /// Reads metadata for `path` without following a final symbolic link.
    #[cfg(target_os = "linux")]
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        // Use normal stat synchronization for the type and logical size.
        let info = statx(
            path,
            libc::STATX_MNT_ID | libc::STATX_TYPE | libc::STATX_SIZE,
            0,
        )?;
        if info.stx_mask & libc::STATX_TYPE == 0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "statx did not report an entry type",
            ));
        }
        let kind = match libc::mode_t::from(info.stx_mode) & libc::S_IFMT {
            libc::S_IFDIR => EntryKind::Directory,
            libc::S_IFREG if info.stx_mask & libc::STATX_SIZE != 0 => {
                EntryKind::File(info.stx_size)
            }
            libc::S_IFREG => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "statx did not report a file size",
                ));
            }
            libc::S_IFLNK => EntryKind::Symlink,
            _ => EntryKind::Special,
        };
        Ok(Self {
            kind,
            mount: mount_id(&info)?,
        })
    }

    #[cfg(not(target_os = "linux"))]
    /// Reads metadata for `path` without following a final symbolic link.
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        let metadata = path.symlink_metadata()?;
        let kind = if metadata.is_dir() {
            EntryKind::Directory
        } else if metadata.is_file() {
            EntryKind::File(metadata.len())
        } else if metadata.is_symlink() {
            EntryKind::Symlink
        } else {
            EntryKind::Special
        };
        Ok(Self {
            kind,
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(windows)]
            directory_reparse_point: directory_reparse_point(&metadata),
        })
    }

    /// Reports whether this entry crosses a filesystem boundary from `parent`.
    pub(crate) fn crosses_from(&self, _parent: &Self) -> io::Result<bool> {
        #[cfg(target_os = "linux")]
        return Ok(self.mount != _parent.mount);
        #[cfg(all(unix, not(target_os = "linux")))]
        return Ok(self.device != _parent.device);
        #[cfg(windows)]
        return Ok(self.directory_reparse_point);
        #[cfg(not(any(unix, windows)))]
        unsupported_mount_check()
    }
}

#[cfg(target_os = "linux")]
/// Calls `statx` without requiring a linked libc `statx` symbol.
fn statx(path: &Path, mask: u32, flags: libc::c_int) -> io::Result<libc::statx> {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};

    let path = CString::new(path.as_os_str().as_bytes())?;
    let mut info = MaybeUninit::<libc::statx>::uninit();
    // Use the syscall so older libc versions need no statx symbol.
    let status = unsafe {
        libc::syscall(
            libc::SYS_statx,
            libc::AT_FDCWD,
            path.as_ptr(),
            libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT | flags,
            mask,
            info.as_mut_ptr(),
        )
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    // A successful statx initializes the buffer; its mask identifies the
    // available optional fields.
    Ok(unsafe { info.assume_init() })
}

#[cfg(target_os = "linux")]
/// Returns the device and mount identifiers, or an unsupported error if absent.
fn mount_id(info: &libc::statx) -> io::Result<(u32, u32, u64)> {
    if info.stx_mask & libc::STATX_MNT_ID == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "statx did not report a mount ID",
        ));
    }
    Ok((info.stx_dev_major, info.stx_dev_minor, info.stx_mnt_id))
}

#[cfg(windows)]
/// Identifies directory reparse points, including junctions and mounted folders.
fn directory_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    // Inspect the entry itself. Junctions and mounted folders are directory
    // reparse points; is_dir() alone can omit directory links.
    metadata.file_attributes() & (DIRECTORY | REPARSE_POINT) == (DIRECTORY | REPARSE_POINT)
}

#[cfg(not(any(unix, windows)))]
/// Returns an unsupported error where filesystem-boundary checks are unavailable.
fn unsupported_mount_check() -> io::Result<bool> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "mount boundary checks are unavailable on this platform",
    ))
}
