//! Restore legacy quarantines. Current cleanups create no quarantine and cannot be undone here.
//!
//! # Example
//! ```sh
//! purgo restore /path/to/old-quarantine
//! ```

use crate::{MANIFEST, Result, present, relative_path::RelativePath};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
struct RecoveryEntry {
    path: RelativePath,
}

#[derive(Deserialize)]
struct RecoveryManifest {
    root: PathBuf,
    items: Vec<RecoveryEntry>,
}

/// Restore legacy quarantined directories described by the manifest in `dir`.
///
/// Validates the complete plan before moving anything, then attempts every item.
/// Missing slots are treated as already restored only when the original
/// destination is a canonical directory; this permits retry after interrupted
/// restores. Item failures are reported together as an incomplete restore.
pub(crate) fn restore(dir: &Path) -> Result<()> {
    let dir = dir.canonicalize()?;
    let manifest = dir.join(MANIFEST);
    if !manifest.symlink_metadata()?.is_file() {
        return Err(format!("recovery manifest is not a regular file: {manifest:?}").into());
    }
    let plan: RecoveryManifest = serde_json::from_slice(&fs::read(&manifest)?)?;
    validate_plan(&plan)?;
    for item in &plan.items {
        let target = plan.root.join(item.path.as_path());
        if target.starts_with(&dir) || dir.starts_with(&target) {
            return Err(format!("restore destination overlaps quarantine: {target:?}").into());
        }
    }

    let mut failures = 0;
    for (index, item) in plan.items.iter().enumerate() {
        let slot = dir.join(index.to_string());
        let target = plan.root.join(item.path.as_path());
        match restore_item(&slot, &target) {
            Ok(true) => println!("RESTORED {:?}", item.path),
            Ok(false) => {}
            Err(error) => {
                eprintln!("restore {:?}: {error}", item.path);
                failures += 1;
            }
        }
    }
    if failures != 0 {
        return Err(format!("restore incomplete: {failures} item(s) failed").into());
    }
    Ok(())
}

/// Check the manifest root and reject duplicate or ancestor-overlapping paths.
fn validate_plan(plan: &RecoveryManifest) -> Result<()> {
    if !plan.root.is_absolute() {
        return Err("recovery root must be absolute".into());
    }
    require_canonical_directory(&plan.root)?;

    let mut paths = BTreeSet::new();
    for item in &plan.items {
        let path = item.path.as_path();
        if !paths.insert(path) {
            return Err(format!("duplicate recovery path: {path:?}").into());
        }
    }
    for path in &paths {
        if let Some(ancestor) = path
            .ancestors()
            .skip(1)
            .find(|parent| paths.contains(parent))
        {
            return Err(format!("overlapping recovery paths: {ancestor:?} and {path:?}").into());
        }
    }
    Ok(())
}

// With the original manifest format, a missing slot can mean an item was
// never moved or was already restored. In either case we expect a directory
// at the original path.
/// Restore one slot; return `false` when its destination was already restored.
///
/// A missing slot with a missing or non-canonical destination is an error.
fn restore_item(slot: &Path, target: &Path) -> Result<bool> {
    if present(slot)? {
        move_directory(slot, target)?;
        return Ok(true);
    }
    let target_parent = target
        .parent()
        .ok_or("missing restore destination parent")?;
    require_canonical_directory(target_parent)?;
    if !present(target)? {
        return Err(format!("missing recovery slot {slot:?} and destination {target:?}").into());
    }
    require_canonical_directory(target)?;
    // A previous restore may have renamed the item but failed to sync.
    sync_directory(target_parent)?;
    sync_directory(slot.parent().ok_or("missing quarantine parent")?)?;
    Ok(false)
}

/// Move a directory without replacing an existing destination, then sync both
/// parent directories where supported. Sync failures are returned even though
/// the rename may already have happened; a subsequent restore can recognize it.
fn move_directory(source: &Path, target: &Path) -> Result<()> {
    let source_parent = source.parent().ok_or("missing source parent")?;
    let target_parent = target.parent().ok_or("missing destination parent")?;
    require_canonical_directory(source_parent)?;
    require_canonical_directory(target_parent)?;
    require_canonical_directory(source)?;
    rename_no_replace(source, target).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            format!("destination already exists: {target:?}")
        } else {
            format!("renaming {source:?} to {target:?}: {error}")
        }
    })?;
    // Persist the new name before syncing removal of the old one.
    sync_directory(target_parent)?;
    sync_directory(source_parent)
}

/// Require `path` to be a directory whose spelling matches its canonical path.
fn require_canonical_directory(path: &Path) -> Result<()> {
    let metadata = path
        .symlink_metadata()
        .map_err(|error| format!("checking directory {path:?}: {error}"))?;
    if !metadata.is_dir() || path.canonicalize()?.as_os_str() != path.as_os_str() {
        return Err(format!("directory changed or is not canonical: {path:?}").into());
    }
    Ok(())
}

#[cfg(unix)]
/// Flush a directory's metadata; open or sync failures are returned.
fn sync_directory(path: &Path) -> Result<()> {
    fs::File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("syncing directory {path:?}: {error}").into())
}

#[cfg(not(unix))]
/// Directory syncing is unsupported by the standard library on Windows; no-op.
fn sync_directory(_path: &Path) -> Result<()> {
    // Opening and flushing a directory is not supported by std on Windows.
    Ok(())
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "freebsd",
    target_vendor = "apple"
))]
/// Atomically rename without replacement using the platform's exclusive rename
/// primitive (Linux/Android, FreeBSD, or Apple); propagate OS errors.
fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};

    let source = CString::new(source.as_os_str().as_bytes())?;
    let target = CString::new(target.as_os_str().as_bytes())?;

    // The C strings remain valid for the duration of the system call.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let status = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "freebsd")]
    let status = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_vendor = "apple")]
    let status = unsafe { libc::renamex_np(source.as_ptr(), target.as_ptr(), libc::RENAME_EXCL) };

    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
/// Rename without replacement or cross-volume copying, requesting write-through.
/// Windows API errors, including invalid NUL-containing paths, are returned.
fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(source: *const u16, target: *const u16, flags: u32) -> i32;
    }
    const MOVEFILE_WRITE_THROUGH: u32 = 0x08;

    let source: Vec<_> = source.as_os_str().encode_wide().chain([0]).collect();
    let target: Vec<_> = target.as_os_str().encode_wide().chain([0]).collect();
    if source[..source.len() - 1].contains(&0) || target[..target.len() - 1].contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains a NUL",
        ));
    }
    // Both buffers are NUL terminated; no replacement or cross-volume copy is enabled.
    let status = unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if status == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "freebsd",
    target_vendor = "apple",
    windows
)))]
/// No atomic no-replace rename primitive is implemented for this platform.
fn rename_no_replace(_source: &Path, _target: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic no-replace rename is unavailable",
    ))
}
