//! Conservative Windows security-descriptor comparison for compression.
//!
//! Mandatory integrity-label ACEs are compared in addition to the owner, group,
//! and DACL. Audit SACL ACEs and other privilege-gated SACL data are not
//! compared; a match is not proof that every Windows security attribute agrees.

use std::{fs::File, io};

use std::os::windows::io::AsRawHandle;
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
use windows_sys::Win32::{
    Foundation::{HANDLE, LocalFree},
    Security::{
        ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, EqualSid, GROUP_SECURITY_INFORMATION, GetAce,
        GetSecurityDescriptorControl, LABEL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
        SE_DACL_AUTO_INHERIT_REQ, SE_DACL_AUTO_INHERITED, SE_DACL_PRESENT, SE_DACL_PROTECTED,
        SE_GROUP_DEFAULTED, SE_OWNER_DEFAULTED,
    },
};

/// Compare owner, group, DACL, mandatory labels, and relevant control flags.
///
/// Ordinary files inheriting the same directory ACL and integrity label remain
/// eligible. A custom source DACL/label will not match the temp file's defaults.
/// Audit SACL ACEs and privilege-gated SACL data are intentionally not compared.
pub(in crate::compression) fn security_matches(source: &File, archive: &File) -> io::Result<bool> {
    let source = Descriptor::read(source)?;
    let archive = Descriptor::read(archive)?;
    Ok(source.matches(&archive))
}

/// A file's security descriptor; the other pointers borrow from `descriptor`.
struct Descriptor {
    descriptor: *mut core::ffi::c_void,
    owner: *mut core::ffi::c_void,
    group: *mut core::ffi::c_void,
    dacl: *mut ACL,
    labels: *mut ACL,
    control: u16,
}

impl Descriptor {
    fn read(file: &File) -> io::Result<Self> {
        let mut owner = core::ptr::null_mut();
        let mut group = core::ptr::null_mut();
        let mut dacl = core::ptr::null_mut();
        let mut labels = core::ptr::null_mut();
        let mut descriptor = core::ptr::null_mut();
        // Requesting LABEL_SECURITY_INFORMATION is available to ordinary users;
        // auditing SACL information is deliberately not requested.
        // SAFETY: the file handle is valid and output pointers are writable.
        let status = unsafe {
            GetSecurityInfo(
                file.as_raw_handle() as HANDLE,
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION
                    | GROUP_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | LABEL_SECURITY_INFORMATION,
                &mut owner,
                &mut group,
                &mut dacl,
                &mut labels,
                &mut descriptor,
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let mut control = 0;
        let mut revision = 0;
        // SAFETY: GetSecurityInfo returned a valid descriptor on success.
        if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0 {
            // SAFETY: descriptor is allocated by the Windows security API.
            let error = io::Error::last_os_error();
            unsafe { LocalFree(descriptor) };
            return Err(error);
        }
        Ok(Self {
            descriptor,
            owner,
            group,
            dacl,
            labels,
            control,
        })
    }

    fn matches(&self, other: &Self) -> bool {
        const RELEVANT_FLAGS: u16 = SE_DACL_PRESENT
            | SE_DACL_PROTECTED
            | SE_DACL_AUTO_INHERITED
            | SE_DACL_AUTO_INHERIT_REQ
            | SE_OWNER_DEFAULTED
            | SE_GROUP_DEFAULTED;
        sid_matches(self.owner, other.owner)
            && sid_matches(self.group, other.group)
            && acl_matches(self.dacl, other.dacl)
            && acl_matches(self.labels, other.labels)
            && (self.control & RELEVANT_FLAGS) == (other.control & RELEVANT_FLAGS)
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: GetSecurityInfo allocated this descriptor with LocalAlloc.
        unsafe { LocalFree(self.descriptor) };
    }
}

/// Two SIDs are equal, or both absent.
fn sid_matches(left: *mut core::ffi::c_void, right: *mut core::ffi::c_void) -> bool {
    if left.is_null() || right.is_null() {
        return left.is_null() && right.is_null();
    }
    // SAFETY: pointers are SIDs owned by their descriptors.
    unsafe { EqualSid(left, right) != 0 }
}

/// Compare ACL headers and initialized ACE records, never unused ACL padding.
fn acl_matches(left: *mut ACL, right: *mut ACL) -> bool {
    if left.is_null() || right.is_null() {
        return left.is_null() && right.is_null();
    }
    // SAFETY: both ACLs are valid descriptor-owned values.
    unsafe {
        if (*left).AclRevision != (*right).AclRevision || (*left).AceCount != (*right).AceCount {
            return false;
        }
        for index in 0..(*left).AceCount as u32 {
            let mut a = core::ptr::null_mut();
            let mut b = core::ptr::null_mut();
            if GetAce(left, index, &mut a) == 0 || GetAce(right, index, &mut b) == 0 {
                return false;
            }
            if !ace_matches(a, b) {
                return false;
            }
        }
        true
    }
}

unsafe fn ace_matches(left: *mut core::ffi::c_void, right: *mut core::ffi::c_void) -> bool {
    let left_len = unsafe { (*(left as *const ACE_HEADER)).AceSize as usize };
    let right_len = unsafe { (*(right as *const ACE_HEADER)).AceSize as usize };
    left_len == right_len
        && unsafe { core::slice::from_raw_parts(left.cast::<u8>(), left_len) }
            == unsafe { core::slice::from_raw_parts(right.cast::<u8>(), right_len) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[test]
    fn matching_inherited_security_is_eligible() {
        let dir = tempfile::tempdir().unwrap();
        let source_path = dir.path().join("source");
        let archive_path = dir.path().join("archive");
        fs::write(&source_path, b"source").unwrap();
        fs::write(&archive_path, b"archive").unwrap();
        let source = File::open(source_path).unwrap();
        let archive = File::open(archive_path).unwrap();
        assert!(security_matches(&source, &archive).unwrap());
    }

    #[test]
    fn explicit_custom_dacl_does_not_match_temp_security() {
        let dir = tempfile::tempdir().unwrap();
        let source_path = dir.path().join("source");
        let archive_path = dir.path().join("archive");
        fs::write(&source_path, b"source").unwrap();
        fs::write(&archive_path, b"archive").unwrap();
        let status = Command::new("icacls")
            .arg(&source_path)
            .args(["/deny", "*S-1-1-0:(WD)"])
            .status()
            .expect("Windows CI provides icacls");
        assert!(status.success(), "icacls failed: {status}");
        let source = File::open(source_path).unwrap();
        let archive = File::open(archive_path).unwrap();
        assert!(!security_matches(&source, &archive).unwrap());
    }
}
