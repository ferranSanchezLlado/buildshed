//! Filesystem primitives shared by recognition, scanning, cleanup, and archiving.
//!
//! Edge checks inspect one parent-to-child edge without following links at the
//! child. Check every edge, including edges to files, before descending or
//! deleting; an error means the edge is unverified.
//!
//! ```text
//! EntryMetadata::read_child(child, parent, expected)
//!   ├─ stat the child itself, never a link target
//!   ├─ kind is not `expected`               ▶ None
//!   ├─ child crosses a filesystem boundary  ▶ None
//!   │    (mount or device; on Windows, a directory reparse point)
//!   └─ otherwise                            ▶ Some(child)
//! ```
//!
//! These path-based checks require a quiescent tree from validation through deletion.

pub(crate) mod list;
pub(crate) mod tree;

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    fmt, fs,
    fs::File,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

#[cfg(not(any(unix, windows)))]
compile_error!("buildshed requires Unix or Windows filesystem boundary checks");

/// A nonempty, normalized path beneath a root. This is a lexical guarantee;
/// callers must still check symlinks and mount boundaries on the filesystem.
pub(crate) struct RelativePath(PathBuf);

impl TryFrom<PathBuf> for RelativePath {
    type Error = io::Error;

    /// Accept ordinary components only, without rewriting the supplied spelling.
    ///
    /// # Examples
    /// `project/build` is valid on Unix; `project/../build` and `./build` are not.
    fn try_from(path: PathBuf) -> Result<Self, Self::Error> {
        let normalized: PathBuf = path.components().collect();
        if path.as_os_str().is_empty()
            || normalized.as_os_str() != path.as_os_str()
            || path.as_os_str().as_encoded_bytes().contains(&0)
            || !path
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid relative path: {path:?}"),
            ));
        }
        Ok(Self(path))
    }
}

impl RelativePath {
    /// Borrow the validated spelling without resolving it on disk.
    pub(crate) fn as_path(&self) -> &Path {
        &self.0
    }
}

impl fmt::Debug for RelativePath {
    /// Quote the path using the platform's native `Path` debug representation.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Platform-specific identity captured from filesystem metadata.
#[derive(Debug, PartialEq)]
pub(crate) struct Identity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    created: Option<SystemTime>,
}

impl Identity {
    /// Captures the available stable identity fields from metadata.
    pub(crate) fn from_metadata(metadata: &fs::Metadata) -> Self {
        Self {
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            created: metadata.created().ok(),
        }
    }
}

/// What an entry is, without following a link.
#[derive(Debug, PartialEq)]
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

impl EntryKind {
    pub(crate) fn is_dir(&self) -> bool {
        matches!(self, Self::Directory)
    }

    pub(crate) fn is_file(&self) -> bool {
        matches!(self, Self::File(_))
    }
}

/// Entry type and platform-specific filesystem identity.
#[derive(Debug, PartialEq)]
pub(crate) struct EntryMetadata {
    pub(crate) kind: EntryKind,
    /// Last modification time of the entry itself.
    pub(crate) modified: SystemTime,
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
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
        Self::read_at(rustix::fs::CWD, &path)
    }

    /// [`Self::read`] for `name` in the open directory `dir`.
    #[cfg(target_os = "linux")]
    fn read_at(dir: std::os::fd::BorrowedFd, name: &std::ffi::CStr) -> io::Result<Self> {
        // Use normal stat synchronization for the type and logical size.
        let info = statx(
            dir,
            name,
            libc::STATX_MNT_ID | libc::STATX_TYPE | libc::STATX_SIZE | libc::STATX_MTIME,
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
            modified: modified(&info)?,
            mount: mount_id(&info)?,
        })
    }

    /// Reads metadata for `path` without following a final symbolic link.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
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
            modified: metadata.modified()?,
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(windows)]
            directory_reparse_point: directory_reparse_point(&metadata),
        })
    }

    /// Reads the child at `path`, returning `None` if its kind is not
    /// `expected` or it crosses a filesystem boundary from `parent`.
    pub(crate) fn read_child(
        path: &Path,
        parent: &Self,
        expected: fn(&EntryKind) -> bool,
    ) -> io::Result<Option<Self>> {
        let child = Self::read(path)?;
        Ok((expected(&child.kind) && !child.crosses_from(parent)).then_some(child))
    }

    /// Reports whether this entry crosses a filesystem boundary from `parent`.
    pub(crate) fn crosses_from(&self, _parent: &Self) -> bool {
        #[cfg(target_os = "linux")]
        return self.mount != _parent.mount;
        #[cfg(all(unix, not(target_os = "linux")))]
        return self.device != _parent.device;
        #[cfg(windows)]
        return self.directory_reparse_point;
    }
}

/// Reports whether `dir` is a directory on the same filesystem as its parent.
pub(crate) fn check_root_boundary(dir: &Path) -> io::Result<bool> {
    let Some(parent) = dir.parent() else {
        return Ok(false);
    };
    let parent = EntryMetadata::read(parent)?;
    Ok(EntryMetadata::read_child(dir, &parent, EntryKind::is_dir)?.is_some())
}

/// Reports whether the working directory lies inside `dir`, which must be canonical.
///
/// Compares physical paths: the working directory may have been reached through a
/// symlink, or lack the Windows extended-length prefix.
pub(crate) fn contains_working_directory(dir: &Path) -> io::Result<bool> {
    Ok(std::env::current_dir()?.canonicalize()?.starts_with(dir))
}

/// Reports whether `path` is spelled exactly as its canonical physical path.
pub(crate) fn is_canonical(path: &Path) -> io::Result<bool> {
    Ok(path.canonicalize()?.as_os_str() == path.as_os_str())
}

/// Raise the soft open-file limit to the hard limit. Directory removal keeps
/// one handle per level of the tree it deletes, and macOS starts processes at
/// 256. Failure leaves the limit unchanged.
#[cfg(unix)]
pub(crate) fn raise_open_file_limit() {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes only into the provided struct.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return;
    }
    // macOS rejects soft limits above OPEN_MAX from <sys/syslimits.h>.
    #[cfg(target_vendor = "apple")]
    let wanted = limit.rlim_max.min(10240);
    #[cfg(not(target_vendor = "apple"))]
    let wanted = limit.rlim_max;
    if wanted > limit.rlim_cur {
        limit.rlim_cur = wanted;
        // SAFETY: setrlimit reads only the provided struct.
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
    }
}

/// Whether `error` means an entry cannot be read rather than that the scan failed:
/// permission was refused (including macOS privacy protection, `EPERM`), or the
/// entry vanished or changed type since its parent was listed.
pub(crate) fn unreadable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// Count a dangling symlink as present; propagate lookup errors other than `NotFound`.
pub(crate) fn present(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Tests that `dir` can be listed and that every name in it is `known`.
pub(crate) fn holds_only(dir: &Path, known: impl Fn(&str) -> bool) -> bool {
    fs::read_dir(dir).is_ok_and(|mut entries| {
        entries.all(|entry| entry.is_ok_and(|entry| entry.file_name().to_str().is_some_and(&known)))
    })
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

/// Open `path` for appending, creating it if needed. Refuses links, also hard ones.
pub(crate) fn open_append(path: &Path) -> io::Result<File> {
    if present(path)? {
        open_regular(path)?;
    }
    let file = File::options().create(true).append(true).open(path)?;
    #[cfg(unix)]
    let links = file.metadata()?.nlink();
    #[cfg(windows)]
    let links = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{FILE_STANDARD_INFO, FileStandardInfo};
        handle_info::<FILE_STANDARD_INFO>(file.as_raw_handle().cast(), FileStandardInfo)?
            .NumberOfLinks
    };
    if links != 1 {
        return Err(io::Error::other("another file is hard-linked to it"));
    }
    Ok(file)
}

/// Opens the final component itself, even a reparse point, for handle-based inspection.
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

/// Reads one fixed-size `GetFileInformationByHandleEx` structure.
#[cfg(windows)]
pub(crate) fn handle_info<T>(
    handle: windows_sys::Win32::Foundation::HANDLE,
    class: windows_sys::Win32::Storage::FileSystem::FILE_INFO_BY_HANDLE_CLASS,
) -> io::Result<T> {
    use windows_sys::Win32::Storage::FileSystem::GetFileInformationByHandleEx;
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

/// Calls `statx` without requiring a linked libc `statx` symbol.
#[cfg(target_os = "linux")]
fn statx(
    dir: std::os::fd::BorrowedFd,
    name: &std::ffi::CStr,
    mask: u32,
) -> io::Result<libc::statx> {
    use std::{mem::MaybeUninit, os::fd::AsRawFd};

    let mut info = MaybeUninit::<libc::statx>::uninit();
    // Use the syscall so older libc versions need no statx symbol.
    let status = unsafe {
        libc::syscall(
            libc::SYS_statx,
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT,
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

/// Returns the device and mount identifiers, or an unsupported error if absent.
#[cfg(target_os = "linux")]
fn mount_id(info: &libc::statx) -> io::Result<(u32, u32, u64)> {
    if info.stx_mask & libc::STATX_MNT_ID == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "statx did not report a mount ID",
        ));
    }
    Ok((info.stx_dev_major, info.stx_dev_minor, info.stx_mnt_id))
}

/// Returns the modification time, or an unsupported error if absent.
#[cfg(target_os = "linux")]
fn modified(info: &libc::statx) -> io::Result<SystemTime> {
    let unsupported = |message| io::Error::new(io::ErrorKind::Unsupported, message);
    if info.stx_mask & libc::STATX_MTIME == 0 {
        return Err(unsupported("statx did not report a modification time"));
    }
    let time = info.stx_mtime;
    timestamp(time.tv_sec, time.tv_nsec)
        .ok_or_else(|| unsupported("statx modification time is out of range"))
}

/// The time `seconds` from the Unix epoch plus `nanos`, if it can be represented.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn timestamp(seconds: i64, nanos: u32) -> Option<SystemTime> {
    use std::time::Duration;

    let whole = Duration::from_secs(seconds.unsigned_abs());
    let whole = if seconds >= 0 {
        SystemTime::UNIX_EPOCH.checked_add(whole)
    } else {
        SystemTime::UNIX_EPOCH.checked_sub(whole)
    };
    whole?.checked_add(Duration::from_nanos(nanos.into()))
}

/// Identifies directory reparse points, including junctions and mounted folders.
#[cfg(windows)]
fn directory_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    // Inspect the entry itself. Junctions and mounted folders are directory
    // reparse points; is_dir() alone can omit directory links.
    metadata.file_attributes() & (DIRECTORY | REPARSE_POINT) == (DIRECTORY | REPARSE_POINT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_normal_paths() {
        for path in [
            "",
            ".",
            "../outside",
            "project/../outside",
            "name\0suffix",
            "/absolute",
        ] {
            assert!(RelativePath::try_from(PathBuf::from(path)).is_err());
        }
        let path = Path::new("project").join("build");
        assert_eq!(
            RelativePath::try_from(path.clone()).unwrap().as_path(),
            path
        );
    }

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
