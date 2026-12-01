//! Recognizes .NET restore output and review-only build/test artifacts.
use super::{Context, file};
use std::{ffi::OsStr, fs};

/// No fixed manifest names; .NET project files are identified by extension.
pub(super) const MANIFESTS: &[&str] = &[];

/// Matches an `obj` directory when project assets and a project file are present.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    if ctx.name != "obj" || !file(ctx.output, "project.assets.json") {
        return Ok(None);
    }

    for entry in fs::read_dir(ctx.parent)? {
        let entry = entry?;
        if matches!(
            entry.path().extension().and_then(OsStr::to_str),
            Some("csproj" | "fsproj" | "vbproj")
        ) && entry.file_type()?.is_file()
        {
            return Ok(Some(super::Match::build(
                "dotnet restore, then dotnet build",
            )));
        }
    }
    Ok(None)
}

// Build and test logs are review evidence, never automatic cleanup candidates.
/// Identifies .NET test-result and binary-log files for manual review.
pub(crate) fn review_file(name: &OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    [b".trx".as_slice(), b".binlog".as_slice()]
        .iter()
        .any(|suffix| {
            bytes.len() >= suffix.len()
                && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_logs_are_narrow_review_only_markers() {
        assert!(review_file(OsStr::new("test-results.TRX")));
        assert!(review_file(OsStr::new("build.BINLOG")));
        assert!(!review_file(OsStr::new("application.dll")));
        assert!(!review_file(OsStr::new("notes.trx.backup")));
    }
}
