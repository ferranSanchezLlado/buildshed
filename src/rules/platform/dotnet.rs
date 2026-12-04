//! .NET restore output.
use crate::rules::{Context, Match, file};
use std::{ffi::OsStr, fs};

/// Matches an `obj` directory holding restore assets beside a project file.
pub(crate) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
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
            return Ok(Some(Match::build("dotnet restore, then dotnet build")));
        }
    }
    Ok(None)
}
