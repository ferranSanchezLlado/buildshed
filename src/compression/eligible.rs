//! File eligibility for compression, recorded as a [`Stamp`] at discovery.
//!
//! The checks themselves are platform code: Unix checks use path metadata and
//! xattrs; Windows checks use the opened handle and conservatively reject
//! metadata that cannot round-trip.

use super::sys;
use std::{io, path::Path, time::SystemTime};

/// Identity, length, and nanosecond change times captured at discovery.
#[derive(Debug, PartialEq)]
pub(crate) struct Stamp {
    pub(super) identity: sys::FileId,
    pub(crate) bytes: u64,
    pub(crate) modified: SystemTime,
    pub(super) changed: sys::Time,
}

impl Stamp {
    /// Reject links, executables, sparse or protected files, and metadata a
    /// byte stream cannot carry; otherwise capture the file's stamp.
    pub(crate) fn read(path: &Path) -> io::Result<Option<Self>> {
        sys::eligible_stamp(path)
    }
}
