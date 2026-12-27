//! Directory listings that carry each entry's metadata.
//!
//! A listing is read in full and its directory closed before any entry is
//! visited, so open handles do not grow with depth.
//!
//! macOS returns names and metadata together from `getattrlistbulk`, which
//! avoids one path lookup per entry. For a mount point that call describes the
//! covered directory, but says so; it is read again by path, which reveals the
//! filesystem boundary. Only APFS is trusted with the call: for filesystems
//! without it, the kernel substitutes a version that silently leaves out
//! entries it cannot read. Everything else is read entry by entry.

use super::{EntryKind, EntryMetadata};
use rayon::prelude::*;
use std::{ffi::OsString, io, path::Path};

/// One directory entry, as [`EntryMetadata::read`] describes it.
pub(crate) struct Entry {
    pub(crate) name: OsString,
    pub(crate) metadata: io::Result<EntryMetadata>,
}

/// Visit the `entries` of one directory in order, and in parallel unless they are few and
/// lead to at most one other: waking threads would take longer than most visits to files.
pub(crate) fn visit<T: Send>(entries: &[Entry], each: impl Fn(&Entry) -> T + Sync) -> Vec<T> {
    let directory = |entry: &&Entry| matches!(&entry.metadata, Ok(found) if found.kind.is_dir());
    if entries.len() < 64 && entries.iter().filter(directory).nth(1).is_none() {
        return entries.iter().map(each).collect();
    }
    entries.par_iter().map(&each).collect()
}

/// Logical bytes of the files below `dir` on its filesystem, without what cannot be read.
pub(crate) fn bytes(dir: &Path, metadata: &EntryMetadata) -> u64 {
    let sizes = visit(&list(dir).unwrap_or_default(), |entry| {
        match &entry.metadata {
            Ok(found) if found.crosses_from(metadata) => 0,
            Ok(found) => match found.kind {
                EntryKind::Directory => bytes(&dir.join(&entry.name), found),
                EntryKind::File(bytes) => bytes,
                EntryKind::Symlink | EntryKind::Special => 0,
            },
            Err(_) => 0,
        }
    });
    sizes.iter().sum()
}

/// List `dir` in directory order.
///
/// # Errors
/// Fails if `dir` cannot be listed, or is listable but not searchable.
#[cfg(not(target_os = "linux"))]
pub(crate) fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    Ok(names(dir)?
        .into_par_iter()
        .with_min_len(16)
        .map(|(name, known)| Entry {
            metadata: known.map_or_else(|| EntryMetadata::read(&dir.join(&name)), Ok),
            name,
        })
        .collect())
}

/// List `dir` in directory order, looking entries up in the open directory
/// rather than by their full paths.
#[cfg(target_os = "linux")]
pub(crate) fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    use rustix::fs::{CWD, Mode, OFlags, RawDir, openat};
    use std::{ffi::OsStr, mem::MaybeUninit, os::fd::AsFd, os::unix::ffi::OsStrExt};

    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let dir = openat(CWD, dir, flags, Mode::empty())?;
    let dir = dir.as_fd();
    // Listing needs only read permission; using the entries needs search too.
    EntryMetadata::read_at(dir, c".")?;
    let mut names = Vec::new();
    {
        // Gone before the threads below, which may start on another subtree.
        let mut buffer = [MaybeUninit::uninit(); 32 * 1024];
        let mut raw = RawDir::new(dir, &mut buffer);
        while let Some(entry) = raw.next() {
            let name = entry?.file_name().to_owned();
            if ![c".", c".."].contains(&name.as_c_str()) {
                names.push(name);
            }
        }
    }
    Ok(names
        .into_par_iter()
        .with_min_len(16)
        .map(|name| Entry {
            metadata: EntryMetadata::read_at(dir, &name),
            name: OsStr::from_bytes(name.as_bytes()).to_owned(),
        })
        .collect())
}

/// The names in `dir`, with metadata where the listing itself provides it.
#[cfg(not(target_os = "linux"))]
type Names = Vec<(OsString, Option<EntryMetadata>)>;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use read_names as names;

#[cfg(not(target_os = "linux"))]
fn read_names(dir: &Path) -> io::Result<Names> {
    // Listing needs only read permission; using the entries needs search too.
    #[cfg(unix)]
    dir.join(".").symlink_metadata()?;
    std::fs::read_dir(dir)?
        .map(|entry| Ok((entry?.file_name(), None)))
        .collect()
}

#[cfg(target_os = "macos")]
fn names(dir: &Path) -> io::Result<Names> {
    match bulk::names(dir)? {
        Some(names) => Ok(names),
        None => read_names(dir),
    }
}

#[cfg(target_os = "macos")]
mod bulk {
    use super::Names;
    use crate::fs::{EntryKind, EntryMetadata, timestamp};
    use std::{
        ffi::OsStr,
        fs::File,
        io,
        mem::MaybeUninit,
        os::{
            fd::AsRawFd,
            unix::{
                ffi::OsStrExt,
                fs::{MetadataExt, OpenOptionsExt},
            },
        },
        path::Path,
    };

    // Object types from <sys/vnode.h>.
    const VREG: u32 = 1;
    const VDIR: u32 = 2;
    const VLNK: u32 = 5;

    /// From <sys/attr.h>; missing in `libc`.
    const ATTR_CMN_ERROR: u32 = 0x2000_0000;

    /// Attributes every entry must report before its metadata is trusted.
    const COMMON: u32 = libc::ATTR_CMN_NAME
        | libc::ATTR_CMN_DEVID
        | libc::ATTR_CMN_OBJTYPE
        | libc::ATTR_CMN_MODTIME;

    /// Whether `directory` is on APFS.
    fn supported(directory: &File) -> io::Result<bool> {
        let mut info = MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: fstatfs writes only into the provided struct.
        if unsafe { libc::fstatfs(directory.as_raw_fd(), info.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a successful fstatfs initializes the struct.
        let name = unsafe { info.assume_init() }.f_fstypename;
        Ok(name.map(|c| c as u8).starts_with(b"apfs\0"))
    }

    /// The entries of `dir`, or `None` if its filesystem is not supported.
    pub(super) fn names(dir: &Path) -> io::Result<Option<Names>> {
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(dir)?;
        if !supported(&file)? {
            return Ok(None);
        }
        let mut request = libc::attrlist {
            bitmapcount: libc::ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: libc::ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_ERROR | COMMON,
            volattr: 0,
            dirattr: libc::ATTR_DIR_MOUNTSTATUS,
            fileattr: libc::ATTR_FILE_DATALENGTH,
            forkattr: 0,
        };
        // Entries are 4-byte aligned; 32 KiB holds a few hundred of them.
        let mut buffer = [0_u8; 32 * 1024];
        // APFS counts every entry as a link, besides the two of the directory itself,
        // but no further than 65,535.
        let links = file.metadata()?.nlink();
        let expected = links.checked_sub(2).filter(|_| links < u16::MAX.into());
        let mut names = Names::new();
        loop {
            // SAFETY: the kernel reads `request` and writes at most
            // `buffer.len()` bytes into `buffer`; both outlive the call.
            let count = unsafe {
                libc::getattrlistbulk(
                    file.as_raw_fd(),
                    (&raw mut request).cast(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    0,
                )
            };
            match count {
                0 => return Ok(Some(names)),
                ..0 => match io::Error::last_os_error() {
                    error if error.kind() == io::ErrorKind::Interrupted => continue,
                    error => return Err(error),
                },
                _ => (),
            }
            let mut rest = buffer.as_slice();
            for _ in 0..count {
                let (entry, tail) = Record(rest)
                    .u32()
                    .and_then(|length| rest.split_at_checked(length as usize))
                    .ok_or(io::ErrorKind::InvalidData)?;
                names.push(parse(entry).ok_or(io::ErrorKind::InvalidData)?);
                rest = tail;
            }
            // One more call would only confirm the end.
            if expected == Some(names.len() as u64) {
                return Ok(Some(names));
            }
        }
    }

    /// Reads the packed, native-endian fields of one entry.
    struct Record<'a>(&'a [u8]);

    impl Record<'_> {
        fn u32(&mut self) -> Option<u32> {
            let (bytes, rest) = self.0.split_first_chunk()?;
            self.0 = rest;
            Some(u32::from_ne_bytes(*bytes))
        }

        fn i64(&mut self) -> Option<i64> {
            let (bytes, rest) = self.0.split_first_chunk()?;
            self.0 = rest;
            Some(i64::from_ne_bytes(*bytes))
        }
    }

    /// Decode one entry; `None` means the record is malformed. Metadata is
    /// left out for a mount point and whenever an attribute is missing.
    fn parse(entry: &[u8]) -> Option<(std::ffi::OsString, Option<EntryMetadata>)> {
        let mut fields = Record(entry);
        let _length = fields.u32()?;
        // `attribute_set_t`: the attributes this entry actually returned.
        let [common, _, dir, file, _] = [(); 5].map(|()| fields.u32());
        let (common, dir, file) = (common?, dir?, file?);
        let failed = common & ATTR_CMN_ERROR != 0 && fields.u32()? != 0;
        if common & libc::ATTR_CMN_NAME == 0 {
            return None;
        }
        // The name's offset counts from the reference itself.
        let start = entry.len() - fields.0.len();
        let start = start.checked_add_signed(fields.u32()?.cast_signed() as isize)?;
        let end = start.checked_add(fields.u32()? as usize)?;
        let (_nul, name) = entry.get(start..end)?.split_last()?;
        let name = OsStr::from_bytes(name).to_owned();
        if failed || common & COMMON != COMMON {
            return Some((name, None));
        }
        let device = fields.u32()?.cast_signed();
        let kind = fields.u32()?;
        let (seconds, nanos) = (fields.i64()?, fields.i64()?);
        let kind = match kind {
            VREG if file & libc::ATTR_FILE_DATALENGTH != 0 => {
                EntryKind::File(fields.i64()?.cast_unsigned())
            }
            VDIR if dir & libc::ATTR_DIR_MOUNTSTATUS != 0 && fields.u32()? == 0 => {
                EntryKind::Directory
            }
            VLNK => EntryKind::Symlink,
            _ => return Some((name, None)),
        };
        let metadata = timestamp(seconds, nanos.try_into().ok()?).map(|modified| EntryMetadata {
            kind,
            modified,
            device: device as u64,
        });
        Some((name, metadata))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// The listing must agree with a fresh read of every entry, including
    /// names and times that need care when decoded in bulk.
    #[test]
    fn listed_metadata_matches_reading_each_path() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for index in 0..700 {
            let name = format!("{index:03}-{}", "x".repeat(index % 90));
            fs::write(dir.join(name), vec![0; index]).unwrap();
        }
        fs::write(dir.join("ünï cödé"), "text").unwrap();
        fs::create_dir(dir.join("nested")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("missing", dir.join("link")).unwrap();
            std::os::unix::net::UnixListener::bind(dir.join("socket")).unwrap();
        }
        let old = fs::File::options()
            .write(true)
            .open(dir.join("000-"))
            .unwrap();
        old.set_modified(std::time::UNIX_EPOCH - std::time::Duration::from_millis(1500))
            .unwrap();

        let mut listed: Vec<_> = list(dir).unwrap();
        listed.sort_by(|a, b| a.name.cmp(&b.name));
        let mut expected: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        expected.sort();
        assert!(listed.iter().map(|entry| &entry.name).eq(&expected));
        for entry in listed {
            let fresh = EntryMetadata::read(&dir.join(&entry.name)).unwrap();
            assert_eq!(entry.metadata.unwrap(), fresh, "{:?}", entry.name);
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_empty_directory_without_search_permission_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        // Permission checks do not apply to root, as in the Linux test container.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o600)).unwrap();
        let results = [
            list(temp.path()).err(),
            #[cfg(not(target_os = "linux"))]
            read_names(temp.path()).err(),
        ];
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        for error in results {
            assert_eq!(error.unwrap().kind(), io::ErrorKind::PermissionDenied);
        }
    }
}
