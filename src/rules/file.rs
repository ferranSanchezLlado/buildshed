//! Conservative recognition of individual generated files, such as compiler
//! objects and build-tool databases. Ninja, SCons and Java class checks live
//! here; compiler objects are in [`super::native::object`] and TypeScript build
//! info in [`super::javascript::typescript`]. Directory outputs are in [`super`].

use std::{fs, io::Read, path::Path};

use super::{go, javascript::typescript, native::object, python::tools::cython};

/// The kind of generated file a [`recognize`] match found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Hint {
    CompilerObject,
    NinjaLog,
    NinjaDeps,
    SConsign,
    JavaClass,
    TypeScriptBuildInfo,
    GoProgram,
    GoTest,
    Cython,
}

/// A Go program is larger than this; other large files are rarely named like one.
const GO_PROGRAM: u64 = 1 << 20;

/// What Cython makes of an empty file is larger than this, but few other sources are.
const CYTHON_SOURCE: u64 = 1 << 16;

impl Hint {
    pub(crate) const ALL: [Self; 9] = [
        Self::CompilerObject,
        Self::NinjaLog,
        Self::NinjaDeps,
        Self::SConsign,
        Self::JavaClass,
        Self::TypeScriptBuildInfo,
        Self::GoProgram,
        Self::GoTest,
        Self::Cython,
    ];

    /// The `--only` name selecting this kind of file.
    pub(crate) fn tool(self) -> &'static str {
        match self {
            Self::CompilerObject => "object",
            Self::NinjaLog | Self::NinjaDeps => "ninja",
            Self::SConsign => "scons",
            Self::JavaClass => "java",
            Self::TypeScriptBuildInfo => "typescript",
            Self::GoProgram | Self::GoTest => "go",
            Self::Cython => "cython",
        }
    }

    /// Human-readable description for reports.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::CompilerObject => "compiler object",
            Self::NinjaLog => "Ninja build log",
            Self::NinjaDeps => "Ninja dependency database",
            Self::SConsign => "SCons signature database",
            Self::JavaClass => "Java class output",
            Self::TypeScriptBuildInfo => "TypeScript incremental build info",
            Self::GoProgram => "go build, with the project's own flags",
            Self::GoTest => "go test -c, with the project's own flags",
            Self::Cython => "rebuild the extension modules, with Cython",
        }
    }
}

/// Filter ordinary source and data files before inspecting their mount and contents.
pub(crate) fn possible_name(path: &Path, bytes: u64) -> bool {
    let extension = path.extension().and_then(|e| e.to_str());
    matches!(extension, Some("o" | "obj" | "class" | "tsbuildinfo"))
        || matches!(extension, Some("c" | "cpp")) && bytes >= CYTHON_SOURCE
        || possible_program(path) && bytes >= GO_PROGRAM
        || matches!(
            path.file_name().and_then(|n| n.to_str()),
            Some(".ninja_log" | ".ninja_deps" | ".sconsign.dblite")
        )
}

/// Whether `go build` or `go test -c` might have named `path`.
fn possible_program(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        None | Some("test")
    )
}

/// Classifies a generated file from its contents and nearby build evidence in `scope`.
pub(crate) fn recognize(path: &Path, scope: &Path) -> Option<Hint> {
    let parent = path.parent()?;
    let name = path.file_name()?.to_str()?;
    if object::generated_object(path, scope) {
        return Some(Hint::CompilerObject);
    }
    if !regular(path) {
        return None;
    }
    let hint = match name {
        ".ninja_log" if regular(&parent.join("build.ninja")) && ninja_log(path) => Hint::NinjaLog,
        ".ninja_deps" if regular(&parent.join("build.ninja")) && ninja_deps(path) => {
            Hint::NinjaDeps
        }
        ".sconsign.dblite" if regular(&parent.join("SConstruct")) && sconsign_format(path) => {
            Hint::SConsign
        }
        _ if name.ends_with(".class") && java_class(path) && java_source_evidence(path, scope) => {
            Hint::JavaClass
        }
        _ if name.ends_with(".tsbuildinfo") && typescript::matches(path, scope) => {
            Hint::TypeScriptBuildInfo
        }
        _ if name.ends_with(".c") || name.ends_with(".cpp") => {
            return cython(path).then_some(Hint::Cython);
        }
        _ if possible_program(path) => go::program(path, scope)?,
        _ => return None,
    };
    Some(hint)
}

/// Tests whether `path` itself, not a link to it, is a regular file.
pub(super) fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

fn ninja_log(path: &Path) -> bool {
    let Some(bytes) = read_prefix(path, 16) else {
        return false;
    };
    bytes.starts_with(b"# ninja log v5\n")
        || bytes.starts_with(b"# ninja log v6\n")
        || bytes.starts_with(b"# ninja log v7\n")
}

fn ninja_deps(path: &Path) -> bool {
    let Some(bytes) = read_prefix(path, 16) else {
        return false;
    };
    bytes.len() == 16
        && bytes.starts_with(b"# ninjadeps\n")
        && u32::from_le_bytes(bytes[12..16].try_into().unwrap()) == 4
}

/// Reads up to `max` leading bytes of a regular file.
pub(crate) fn read_prefix(path: &Path, max: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    crate::fs::open_regular(path)
        .ok()?
        .take(max as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

// SCons' dblite uses its own pickle-backed DBM framing. Check the stable
// framing bytes, but never deserialize attacker-controlled pickle data.
fn sconsign_format(path: &Path) -> bool {
    read_prefix(path, 4096).is_some_and(|prefix| {
        matches!(prefix.as_slice(), [0x80, 4 | 5, 0x95, ..])
            && prefix
                .windows(b"SCons.SConsign".len())
                .any(|part| part == b"SCons.SConsign")
            && prefix
                .windows(b"SConsignEntry".len())
                .any(|part| part == b"SConsignEntry")
    })
}

/// Checks the class-file magic and a plausible major version.
fn java_class(path: &Path) -> bool {
    let Some(bytes) = read_prefix(path, 8) else {
        return false;
    };
    bytes.len() == 8
        && bytes[..4] == [0xca, 0xfe, 0xba, 0xbe]
        && matches!(u16::from_be_bytes([bytes[6], bytes[7]]), 45..=100)
}

/// Finds the `.java` source of `class` in the nearest Ant, Maven or Gradle project:
/// beside the class, or in the conventional source tree for its output tree.
fn java_source_evidence(class: &Path, scope: &Path) -> bool {
    let Some(parent) = class.parent() else {
        return false;
    };
    for project in crate::rules::ancestors_in_scope(parent, scope) {
        if ["build.xml", "pom.xml", "build.gradle", "build.gradle.kts"]
            .iter()
            .any(|marker| regular(&project.join(marker)))
        {
            if parent == project && regular(&class.with_extension("java")) {
                return true;
            }
            for (output, sources) in [
                ("target/classes", "src/main/java"),
                ("target/test-classes", "src/test/java"),
                ("build/classes/java/main", "src/main/java"),
                ("build/classes/java/test", "src/test/java"),
            ] {
                if let Ok(relative) = class.strip_prefix(project.join(output)) {
                    let source = Path::new(sources).join(relative).with_extension("java");
                    return crate::rules::regular_relative(project, &source);
                }
            }
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    fn write_ninja(root: &Path) {
        fs::write(root.join("build.ninja"), "rule cc\n").unwrap();
        fs::write(root.join(".ninja_log"), b"# ninja log v7\n").unwrap();
        let mut deps = b"# ninjadeps\n".to_vec();
        deps.extend_from_slice(&4_u32.to_le_bytes());
        deps.extend_from_slice(&[0; 4]);
        fs::write(root.join(".ninja_deps"), deps).unwrap();
    }

    #[test]
    fn validates_ninja_cache_contents_and_descriptor() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write_ninja(root);
        assert_eq!(
            recognize(&root.join(".ninja_log"), root),
            Some(Hint::NinjaLog)
        );
        assert_eq!(
            recognize(&root.join(".ninja_deps"), root),
            Some(Hint::NinjaDeps)
        );
        fs::write(root.join(".ninja_log"), "not a log").unwrap();
        assert!(recognize(&root.join(".ninja_log"), root).is_none());
    }

    #[test]
    fn recognizes_scons_format_and_skips_untrusted_waf_pickle() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("SConstruct"), "").unwrap();
        fs::write(
            root.join(".sconsign.dblite"),
            b"\x80\x04\x95...SCons.SConsign...SConsignEntry",
        )
        .unwrap();
        fs::write(root.join("wscript"), "").unwrap();
        fs::write(root.join(".wafpickle-0"), [0x80, 5, 0xff]).unwrap();
        assert_eq!(
            recognize(&root.join(".sconsign.dblite"), root),
            Some(Hint::SConsign)
        );
        assert_eq!(recognize(&root.join(".wafpickle-0"), root), None);
    }

    #[test]
    fn java_outputs_need_class_magic_source_and_build_descriptor() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("build.xml"), "<project/>").unwrap();
        fs::write(root.join("Hello.java"), "class Hello {}").unwrap();
        fs::write(
            root.join("Hello.class"),
            [0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 61],
        )
        .unwrap();
        assert_eq!(
            recognize(&root.join("Hello.class"), root),
            Some(Hint::JavaClass)
        );
        fs::remove_file(root.join("Hello.java")).unwrap();
        assert!(recognize(&root.join("Hello.class"), root).is_none());
    }

    #[test]
    fn recognizes_maven_classes_from_standard_source_tree() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("pom.xml"), "<project/>").unwrap();
        fs::create_dir_all(root.join("src/main/java/com/acme")).unwrap();
        fs::create_dir_all(root.join("target/classes/com/acme")).unwrap();
        fs::write(root.join("src/main/java/com/acme/App.java"), "class App {}").unwrap();
        fs::write(
            root.join("target/classes/com/acme/App.class"),
            [0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 61],
        )
        .unwrap();
        assert_eq!(
            recognize(&root.join("target/classes/com/acme/App.class"), root),
            Some(Hint::JavaClass)
        );
    }
}
