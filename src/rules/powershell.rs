//! Identifies PowerShell test files and reports for manual review.
use std::ffi::OsStr;

// Pester reports are review-only: they never yield a cleanup candidate.
/// Returns whether a filename has the conventional Pester test-script suffix.
pub(crate) fn test_suite(name: &OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    let suffix = b".tests.ps1";
    bytes.len() >= suffix.len() && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// Returns whether a filename is the Pester test report.
pub(crate) fn test_report(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case("TestResults.xml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pester_review_markers_are_case_insensitive_and_narrow() {
        assert!(test_suite(OsStr::new("Build.Tests.PS1")));
        assert!(!test_suite(OsStr::new("Build.ps1")));
        assert!(test_report(OsStr::new("testresults.XML")));
        assert!(!test_report(OsStr::new("results.xml")));
    }
}
