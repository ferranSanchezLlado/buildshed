//! .NET restore and build output.
//!
//! MSBuild lists every file that it wrote for a project in `obj/`, and deletes
//! those files itself in `dotnet clean`. That list is the only evidence for
//! `bin/`, so `bin/` has to be deleted before `obj/`.
use crate::{
    fs::{EntryKind, EntryMetadata, list::list, read_regular},
    rules::{Context, Match, directory, ends_with_ci, file, read_json, read_text},
};
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

/// The list of the project file whose name precedes it.
const LIST: &str = ".FileListAbsolute.txt";
const LIST_LIMIT: u64 = 16 * 1024 * 1024;
const ASSETS_LIMIT: u64 = 32 * 1024 * 1024;
const SOURCE_LIMIT: u64 = 64 * 1024 * 1024;

/// What only a build writes to `obj/`: the list, a stamp for copied references,
/// and what it compiled. A restore, or an editor that loads the project, writes others.
const BUILT: &[&str] = &["txt", "Up2Date", "CopyComplete", "dll", "exe", "pdb"];

/// Files that packages copy with targets of their own, without an entry in the
/// list: xUnit, and SqlClient for .NET Framework.
const FROM_PACKAGES: &[&str] = &[
    "xunit.abstractions.dll",
    "xunit.v3.runner.utility.netcore.dll",
    "xunit.v3.runner.utility.netfx.dll",
    "Microsoft.Data.SqlClient.SNI.arm64.dll",
    "Microsoft.Data.SqlClient.SNI.arm64.pdb",
    "Microsoft.Data.SqlClient.SNI.x64.dll",
    "Microsoft.Data.SqlClient.SNI.x64.pdb",
    "Microsoft.Data.SqlClient.SNI.x86.dll",
    "Microsoft.Data.SqlClient.SNI.x86.pdb",
];

/// How the files begin that code coverage writes without one, before the name of
/// the assembly, and again in a build that finds nothing else to do.
const COVERAGE: &[&str] = &[
    ".msCoverageSourceRootsMapping_",
    ".msCoverageExtensionSourceRootsMapping_",
    "CoverletSourceRootsMapping_",
];

/// Packages that may have been shipped, and what reads the crash reports of one.
const SHIPPED: &[&str] = &[
    ".nupkg",
    ".snupkg",
    ".vsix",
    ".msi",
    ".msix",
    ".appx",
    ".apk",
    ".aab",
    ".ipa",
    "mapping.txt",
];

/// Matches an `obj` directory holding restore assets beside a project file, or
/// one project's directory in the `obj` of an artifacts layout.
pub(crate) fn obj(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    let artifacts = ctx.project(&["obj"]);
    if ctx.name != "obj" && artifacts.is_none() || !file(ctx.output, "project.assets.json") {
        return Ok(None);
    }
    let found = match artifacts {
        Some(artifacts) => artifacts_project(artifacts, ctx).is_some(),
        None => beside_project(ctx.parent)?,
    };
    Ok(found.then(|| Match::build("dotnet restore, then dotnet build")))
}

/// Matches a `bin` directory in which a build wrote every file, or one
/// project's directory in the `bin` of an artifacts layout.
pub(crate) fn bin(ctx: &Context<'_>) -> Option<Match> {
    // The directory that holds `bin` and `obj`, and the path below each of them.
    let (base, below, project) = if ctx.name == "bin" {
        if !directory(ctx.parent, "obj") || !beside_project(ctx.parent).ok()? {
            return None;
        }
        (ctx.parent, String::new(), None)
    } else {
        let base = ctx.project(&["bin"])?;
        (
            base,
            format!("{}/", ctx.name),
            Some(artifacts_project(base, ctx)?),
        )
    };
    let mut records = Vec::new();
    files(&base.join("obj").join(&below), &mut records).ok()?;
    let built = records.iter().filter(|(path, _)| {
        let extension = path.extension().and_then(OsStr::to_str);
        extension.is_some_and(|extension| BUILT.contains(&extension))
    });
    let built = built.map(|(_, found)| found.modified).max()?;
    let mut listed = HashSet::new();
    for (path, _) in &records {
        let name = path.file_name().and_then(OsStr::to_str);
        let Some(name) = name.and_then(|name| name.strip_suffix(LIST)) else {
            continue;
        };
        let current = match &project {
            Some(project) => project.file_name() == Some(OsStr::new(name)),
            None => is_project(Path::new(name)) && file(base, name),
        };
        if !current {
            continue;
        }
        let text = read_text(path, LIST_LIMIT)?.replace('\\', "/");
        // The tree may have moved since. The lines for the list's own directory
        // tell where it was; `dotnet clean` leaves none.
        let own = format!("/{}/", slashed(path.parent()?.strip_prefix(base).ok()?)?);
        let Some((old, _)) = text.lines().find_map(|line| line.rsplit_once(&own)) else {
            continue;
        };
        let bin = format!("{old}/bin/{below}");
        listed.extend(
            text.lines()
                .filter_map(|line| Some(line.strip_prefix(&bin)?.to_owned())),
        );
    }
    let mut outputs = Vec::new();
    files(ctx.output, &mut outputs).ok()?;
    let sources = project.as_deref().map_or(Some(base), Path::parent)?;
    let rebuilt = |(path, found): &(PathBuf, EntryMetadata)| {
        let Some(name) = path.strip_prefix(ctx.output).ok().and_then(slashed) else {
            return false;
        };
        let (dir, file) = name.split_at(name.rfind('/').map_or(0, |slash| slash + 1));
        let coverage = COVERAGE.iter().find_map(|start| file.strip_prefix(start));
        // ASP.NET's test package copies the first beside their program.
        let assembly = file.strip_suffix(".deps.json").or(coverage);
        let beside = |end| assembly.is_some_and(|it| listed.contains(&format!("{dir}{it}{end}")));
        (listed.contains(&name)
            || FROM_PACKAGES.contains(&file)
            || beside(".dll")
            || beside(".exe"))
            && !name.split('/').any(|part| part.ends_with("publish"))
            && !SHIPPED.iter().any(|end| ends_with_ci(file.as_ref(), end))
            && unedited(path, found, &name, sources)
                .unwrap_or(coverage.is_some() || found.modified <= built)
    };
    (!outputs.is_empty() && outputs.iter().all(rebuilt))
        .then(|| Match::cache("dotnet build [-c Release]").first())
}

/// Whether the file at `path`, `name` in `bin`, still equals the file of the
/// project it is a copy of, if there is one. A program may have stored data in
/// its copy of a database, or someone changed its settings there.
fn unedited(path: &Path, found: &EntryMetadata, name: &str, project: &Path) -> Option<bool> {
    let read = |path: &Path| read_regular(path, SOURCE_LIMIT);
    let below = name.match_indices('/').map(|(slash, _)| &name[slash + 1..]);
    for name in std::iter::once(name).chain(below) {
        let source = project.join(name);
        match EntryMetadata::read(&source) {
            Ok(original) if original.kind.is_file() => {
                let same = || read(path).is_some_and(|text| Some(text) == read(&source));
                return Some(found.kind == original.kind && same());
            }
            Ok(_) => (),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => (),
            Err(_) => return Some(false),
        }
    }
    None
}

fn is_project(path: &Path) -> bool {
    let extension = path.extension().and_then(OsStr::to_str);
    matches!(extension, Some("csproj" | "fsproj" | "vbproj"))
}

fn beside_project(dir: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if is_project(&entry.path()) && entry.file_type()?.is_file() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The project file that `artifacts/obj/<name>/` belongs to. Its restore record
/// holds absolute paths, so look where the project now is relative to that.
fn artifacts_project(artifacts: &Path, ctx: &Context<'_>) -> Option<PathBuf> {
    let obj = format!("obj/{}", ctx.name);
    if !file(artifacts, &format!("{obj}/project.assets.json")) {
        return None;
    }
    let assets = read_json(
        &artifacts.join(&obj).join("project.assets.json"),
        ASSETS_LIMIT,
    )?;
    let restore = &assets["project"]["restore"];
    let path = |key: &str| Some(restore[key].as_str()?.replace('\\', "/"));
    let output = path("outputPath")?;
    let old = output.trim_end_matches('/').strip_suffix(&obj)?;
    let (root, _) = old.trim_end_matches('/').rsplit_once('/')?;
    let project = path("projectPath")?;
    let project = project.strip_prefix(root)?.strip_prefix('/')?;
    let root = artifacts.parent()?;
    (root.starts_with(ctx.scope) && is_project(Path::new(project)) && file(root, project))
        .then(|| root.join(project))
}

/// Collects everything below `dir` but the directories.
fn files(dir: &Path, found: &mut Vec<(PathBuf, EntryMetadata)>) -> io::Result<()> {
    for entry in list(dir)? {
        let (path, metadata) = (dir.join(&entry.name), entry.metadata?);
        match metadata.kind {
            EntryKind::Directory => files(&path, found)?,
            _ => found.push((path, metadata)),
        }
    }
    Ok(())
}

/// A relative path as text with `/` between its names.
fn slashed(path: &Path) -> Option<String> {
    let names: Option<Vec<_>> = path.iter().map(OsStr::to_str).collect();
    Some(names?.join("/"))
}
