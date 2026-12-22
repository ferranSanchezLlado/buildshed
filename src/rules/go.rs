//! Go's vendored dependencies, its module cache, and programs it built.
use super::{Context, Match, all, directory, file, layout, owner, read_text};
use crate::protection::Protection;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

/// Matches a vendored `vendor/`, except those of Go itself, which the standard
/// library and the `go` command are built from.
pub(super) fn vendor(ctx: &Context<'_>) -> Option<Match> {
    let goroot = |dir: &Path| all(dir, &["src/unsafe/unsafe.go", "src/cmd/go.mod"]);
    (ctx.name == "vendor"
        && file(ctx.parent, "go.mod")
        && file(ctx.output, "modules.txt")
        && !ctx.parent.ancestors().any(goroot))
    .then(|| Match::cache("go mod vendor"))
}

/// Whether `dir` is a module cache: `pkg/mod` in a `GOPATH`, or any `GOMODCACHE`
/// whose downloads were checked against the checksum database.
pub(super) fn is_module_cache(dir: &Path) -> bool {
    directory(dir, "cache/download")
        && (layout(dir, &["pkg", "mod"]).is_some() || directory(dir, "cache/download/sumdb"))
}

/// Claims every module cache, so that no part of a read-only module in it, or of
/// a Go release that the `go` command downloaded, is mistaken for an output.
pub(super) fn module_cache(ctx: &Context<'_>) -> Option<Match> {
    is_module_cache(ctx.output)
        .then(|| Match::cache("go mod download").protected(Protection::InstalledPackage))
}

/// Where releases are kept, such as those of GoReleaser.
const RELEASE_DIRS: &[&str] = &["dist", "release", "releases", "download", "downloads"];

/// Whether `path` is a program that Go built from the module around it, in a Git
/// repository, whose ignore rules then tell it from one that was put there.
pub(super) fn program(path: &Path, scope: &Path) -> bool {
    let Some(module) = path.parent().and_then(|dir| owner(dir, scope, &["go.mod"])) else {
        return false;
    };
    let kept = |name: &std::ffi::OsStr| RELEASE_DIRS.iter().any(|dir| name == *dir);
    let within = path.strip_prefix(module).unwrap_or(path);
    let named = || {
        let text = read_text(&module.join("go.mod"), 1024 * 1024)?;
        let name = text.lines().find_map(|line| line.strip_prefix("module "))?;
        let name = name.split("//").next()?.trim().trim_matches('"').to_owned();
        Some(main_module(path)? == name)
    };
    !within.iter().any(kept)
        && module.ancestors().any(|dir| dir.join(".git").exists())
        && named() == Some(true)
}

/// The module whose source tree a Go program was built from, by its build record.
/// See `debug/buildinfo` in Go's library; before Go 1.18 the format was another.
fn main_module(path: &Path) -> Option<String> {
    let mut file = crate::fs::open_regular(path).ok()?;
    let at = build_record(&file)?;
    let mut record = Vec::new();
    file.seek(SeekFrom::Start(at)).ok()?;
    file.take(8 * 1024).read_to_end(&mut record).ok()?;
    if !record.starts_with(b"\xff Go buildinf:") || record.get(15)? & 2 == 0 {
        return None;
    }
    // Two strings, each after its length: the Go version, and the modules.
    let version = usize::from(*record.get(32)?);
    let modules = String::from_utf8_lossy(record.get(33 + version..)?);
    let line = modules
        .lines()
        .find_map(|line| line.strip_prefix("mod\t"))?;
    // Name, version, and a checksum only if the module was downloaded.
    let mut fields = line.split('\t');
    let module = fields.next()?.to_owned();
    fields.skip(1).all(str::is_empty).then_some(module)
}

/// Finds the section with that record in a 64-bit little-endian ELF or Mach-O
/// file. Programs for Windows have none.
fn build_record(file: &File) -> Option<u64> {
    let read = |at: u64, len: usize| {
        let (mut file, mut bytes) = (file, vec![0; len]);
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut bytes).ok().map(|()| bytes)
    };
    let number = |at: u64, len: usize| {
        let bytes = read(at, len)?.into_iter().rev();
        let number = bytes.fold(0, |sum, byte| sum << 8 | u64::from(byte));
        // No offset is larger, and sums of these cannot overflow.
        (number < 1 << 48).then_some(number)
    };
    let named = |at: u64, name: &str| read(at, name.len()).is_some_and(|b| b == name.as_bytes());
    let magic = read(0, 6)?;
    if magic == b"\x7fELF\x02\x01" {
        let section = |index: u64| Some(number(0x28, 8)? + index * 64);
        let names = number(section(number(0x3e, 2)?)? + 0x18, 8)?;
        let found = (0..number(0x3c, 2)?)
            .filter_map(section)
            .find(|at| number(*at, 4).is_some_and(|start| named(names + start, ".go.buildinfo\0")));
        return number(found? + 0x18, 8);
    }
    if !magic.starts_with(b"\xcf\xfa\xed\xfe") {
        return None;
    }
    // The load commands, of which segments hold the headers of their sections.
    let commands = read(32, usize::try_from(number(20, 4)?.min(64 * 1024)).ok()?)?;
    let name = b"__go_buildinfo\0";
    let at = commands.windows(name.len()).position(|part| part == name)?;
    number(32 + at as u64 + 48, 4)
}
