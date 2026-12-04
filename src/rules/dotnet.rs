//! Recognizes .NET restore output.
use super::{Context, file};
use std::{ffi::OsStr, fs};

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
