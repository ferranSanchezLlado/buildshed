//! Go's vendored dependencies, its module cache, and programs it built.
use super::{
    Context, Match, all, directory, file, holds, is_home, layout, lower_hex, owner, read_text,
};
use crate::{fs::holds_only, protection::Protection};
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

/// Matches the build cache of a `GOCACHE` inside a project, but not the user's own. What
/// fuzzing found is in `fuzz/`.
pub(super) fn build_cache(ctx: &Context<'_>) -> Option<Match> {
    let readme = "README=This directory holds cached build artifacts from the Go build system.\n";
    let project = owner(ctx.parent, ctx.scope, &["go.mod"])?;
    let known = |name: &str| {
        let old = ["README", "trim.txt", "testexpire.txt", "log.txt", "fuzz"];
        let since_1_28 = ["size.txt", "cache.log", "cache.1.log", "cache.2.log"];
        old.contains(&name) || since_1_28.contains(&name) || lower_hex(name.as_bytes(), 2)
    };
    let found = !is_home(project)
        && all(ctx.output, &[readme, "trim.txt", "00/", "ff/"])
        && holds_only(ctx.output, known);
    let inputs = directory(ctx.output, "fuzz");
    found.then(|| Match::cache("go build").protected_if(inputs, Protection::LocalData))
}

/// Where releases are kept, such as those of GoReleaser.
const RELEASE_DIRS: &[&str] = &["dist", "release", "releases", "download", "downloads"];

/// Recognizes a program that Go built from the module around it, whose source is
/// still there. It must be in a Git repository, whose ignore rules then tell it
/// from one that was put there. Returns how to build it again.
pub(super) fn program(path: &Path, scope: &Path) -> Option<&'static str> {
    let module = owner(path.parent()?, scope, &["go.mod"])?;
    let kept = |name: &std::ffi::OsStr| RELEASE_DIRS.iter().any(|dir| name == *dir);
    if path.strip_prefix(module).ok()?.iter().any(kept)
        || !module.ancestors().any(|dir| dir.join(".git").exists())
    {
        return None;
    }
    let (package, built_from) = build_info(path)?;
    let text = read_text(&module.join("go.mod"), 1024 * 1024)?;
    let name = text.lines().find_map(|line| line.strip_prefix("module "))?;
    let name = name.split("//").next()?.trim().trim_matches('"');
    // `go test -c` links a package that it names after the tested one.
    let tested = package.strip_suffix(".test");
    let below = tested.unwrap_or(&package).strip_prefix(name)?;
    let source = |path: &Path| {
        let stem = path.to_str().and_then(|path| path.strip_suffix(".go"));
        stem.is_some_and(|stem| stem.ends_with("_test") == tested.is_some())
    };
    let found = match below.strip_prefix('/') {
        Some(dir) => directory(module, dir) && holds(&module.join(dir), source, 0),
        None => below.is_empty() && holds(module, source, 0),
    };
    (built_from == name && found).then_some(match tested {
        Some(_) => "go test -c, with the project's own flags",
        None => "go build, with the project's own flags",
    })
}

/// The package that a Go program was linked from, and its module if that was a
/// source tree, by its build record. See `debug/buildinfo` in Go's library; before
/// Go 1.18 the format was another.
fn build_info(path: &Path) -> Option<(String, String)> {
    let mut file = crate::fs::open_regular(path).ok()?;
    let at = build_record(&file)?;
    let mut record = Vec::new();
    file.seek(SeekFrom::Start(at)).ok()?;
    file.take(1024 * 1024).read_to_end(&mut record).ok()?;
    if !record.starts_with(b"\xff Go buildinf:") || record.get(15)? & 2 == 0 {
        return None;
    }
    // Two strings, each after its length: the Go version, and the modules, which
    // have 16 bytes around them.
    let mut rest = record.get(33 + usize::from(*record.get(32)?)..)?;
    let mut length = 0;
    for shift in [0, 7, 14] {
        let (&byte, after) = rest.split_first()?;
        rest = after;
        length |= usize::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            break;
        }
    }
    let modules = rest.get(16..length.checked_sub(16)?)?;
    let mut lines = std::str::from_utf8(modules).ok()?.lines();
    let package = lines.next()?.strip_prefix("path\t")?;
    // Name, version, and a checksum only if the module was downloaded.
    let mut fields = lines.next()?.strip_prefix("mod\t")?.split('\t');
    let module = fields.next()?;
    let local = fields.skip(1).all(str::is_empty) && modules.ends_with(b"\n");
    local.then(|| (package.to_owned(), module.to_owned()))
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

#[test]
fn a_build_cache_inside_a_module_goes_without_fuzzing_inputs() {
    use crate::rules::tests::matched;
    use std::fs;
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join(".gocache");
    let found = || matched(&output, root.path()).map(|rule| rule.protection);
    fs::create_dir_all(output.join("00")).unwrap();
    fs::create_dir(output.join("ff")).unwrap();
    fs::write(output.join("trim.txt"), "1798284598").unwrap();
    fs::write(output.join("README"), "Mine").unwrap();
    fs::write(root.path().join("go.mod"), "").unwrap();
    assert_eq!(found(), None);
    let readme = "This directory holds cached build artifacts from the Go build system.\n";
    fs::write(output.join("README"), readme).unwrap();
    assert_eq!(found(), Some(None));
    fs::write(output.join("cache.log"), "").unwrap();
    assert_eq!(found(), Some(None));
    fs::create_dir(output.join("golangci-lint")).unwrap();
    assert_eq!(found(), None);
    fs::remove_dir(output.join("golangci-lint")).unwrap();
    fs::create_dir(output.join("fuzz")).unwrap();
    assert_eq!(found(), Some(Some(Protection::LocalData)));
    fs::remove_file(root.path().join("go.mod")).unwrap();
    assert_eq!(found(), None);
}
