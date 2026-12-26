//! Relocatable compiler objects (`.o`, `.obj`) backed by a same-stem source.
//!
//! The header must be an ELF, Mach-O or COFF object, never an executable or
//! library image. Then either a build file sits beside the source, or the
//! nearest Makefile names the object with a literal source prerequisite, or the compiler
//! recorded its source for that Makefile.

use std::path::Path;

use crate::rules::file::{read_prefix, regular};

const HEADER_BYTES: usize = 56;
const SOURCE_EXTENSIONS: &[&str] = &["c", "cc", "cpp", "cxx", "m", "mm"];
pub(super) const MAKEFILES: &[&str] = &["GNUmakefile", "makefile", "Makefile"];
const OTHER_BUILD_FILES: &[&str] = &["CMakeLists.txt", "meson.build", "SConstruct", "build.ninja"];
const BIGOBJ_CLASS_ID: [u8; 16] = [
    0xc7, 0xa1, 0xba, 0xd1, 0xee, 0xba, 0xa9, 0x4b, 0xaf, 0x20, 0xfa, 0xf6, 0x6a, 0xa4, 0xdc, 0xb8,
];

/// True for a regular relocatable object whose same-stem source and build
/// description make the generated-file interpretation credible.
pub(crate) fn generated_object(path: &Path, scope: &Path) -> bool {
    if !matches!(path.extension().and_then(|s| s.to_str()), Some("o" | "obj")) {
        return false;
    }
    // read_prefix opens without following a final link and rejects non-regular files.
    if !read_prefix(path, HEADER_BYTES).is_some_and(|header| valid_relocatable_header(&header)) {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if source_beside(path)
        && MAKEFILES
            .iter()
            .chain(OTHER_BUILD_FILES)
            .any(|name| regular(&parent.join(name)))
    {
        return true;
    }
    // Out-of-source Make rules commonly say `obj/unit.o: src/unit.c`. Accept a
    // literal target and source prerequisite; do not expand recipes or variables.
    for owner in crate::rules::ancestors_in_scope(parent, scope) {
        let Some(makefile) = MAKEFILES
            .iter()
            .map(|name| owner.join(name))
            .find(|file| file.symlink_metadata().is_ok())
        else {
            continue;
        };
        return recorded_source(owner, path) || literal_make_rule(&makefile, owner, path);
    }
    false
}

/// Whether a source of the same name lies beside `object`.
pub(super) fn source_beside(object: &Path) -> bool {
    SOURCE_EXTENSIONS
        .iter()
        .any(|extension| regular(&object.with_extension(extension)))
}

/// Tests that the dependencies which the compiler wrote for `output`, in `owner`, name an
/// existing source first. Automake, Git's Makefile and `-MMD` keep them in these places.
pub(super) fn recorded_source(owner: &Path, output: &Path) -> bool {
    let relative = output
        .strip_prefix(owner)
        .map(|path| path.with_extension(""));
    let (Ok(relative), Some(dir)) = (relative, output.parent()) else {
        return false;
    };
    let Some(stem) = relative.file_name().and_then(|stem| stem.to_str()) else {
        return false;
    };
    [
        format!(".deps/{stem}.Po"),
        format!(".deps/{stem}.Plo"),
        format!("{stem}.d"),
        format!("{stem}.o.d"),
        format!(".depend/{stem}.o.d"),
    ]
    .iter()
    .filter_map(|name| read_prefix(&dir.join(name), 4096))
    .any(|start| {
        let start = String::from_utf8_lossy(&start);
        let Some((target, prerequisites)) = start.split_once(':') else {
            return false;
        };
        let source = prerequisites.split_whitespace().find(|word| *word != "\\");
        // Automake calls the object `TARGET-SOURCE.o` if the target has its own flags.
        let target = Path::new(target);
        let same = target.extension() == output.extension();
        target.with_extension("") == relative
            && (same || target.extension() == Some("lo".as_ref()))
            && source.is_some_and(|source| {
                let source = Path::new(source);
                let name = source.file_stem().and_then(|name| name.to_str());
                name.and_then(|name| stem.strip_suffix(name))
                    .is_some_and(|rest| rest.is_empty() || rest.ends_with('-'))
                    && existing_source(source, owner)
            })
    })
}

/// Looks for `TARGET: … SOURCE …` with `output` as the literal target.
fn literal_make_rule(makefile: &Path, owner: &Path, output: &Path) -> bool {
    let Some(text) = crate::rules::read_text(makefile, 128 * 1024) else {
        return false;
    };
    let Ok(relative) = output.strip_prefix(owner) else {
        return false;
    };
    text.lines()
        .filter(|line| !line.starts_with(char::is_whitespace))
        .any(|line| {
            let Some((target, prerequisites)) = line
                .split(['#', ';'])
                .next()
                .and_then(|line| line.split_once(':'))
            else {
                return false;
            };
            let target = Path::new(target.trim_end());
            target == relative
                && prerequisites
                    .split_whitespace()
                    .map(Path::new)
                    .any(|source| literal_source_prerequisite(source, owner, output))
        })
}

/// Accepts a plain relative source path with the object's stem and a C-family extension.
fn literal_source_prerequisite(source: &Path, owner: &Path, output: &Path) -> bool {
    source.file_stem() == output.file_stem() && existing_source(source, owner)
}

fn existing_source(source: &Path, owner: &Path) -> bool {
    crate::rules::plain_relative(source)
        && source
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| SOURCE_EXTENSIONS.contains(&extension))
        && crate::rules::regular_relative(owner, source)
}

/// Accepts ELF `ET_REL`, Mach-O `MH_OBJECT`, or a COFF object header.
fn valid_relocatable_header(bytes: &[u8]) -> bool {
    if bytes.len() >= 20 && bytes.starts_with(b"\x7fELF") {
        let kind = match bytes[5] {
            1 => u16::from_le_bytes([bytes[16], bytes[17]]),
            2 => u16::from_be_bytes([bytes[16], bytes[17]]),
            _ => return false,
        };
        return kind == 1; // ET_REL, not executable, shared object, or core.
    }
    if bytes.len() >= 16 {
        // MH_OBJECT is 1, encoded in the byte order identified by the magic.
        match &bytes[..4] {
            b"\xfe\xed\xfa\xce" | b"\xfe\xed\xfa\xcf" => {
                return bytes[12..16] == 1u32.to_be_bytes();
            }
            b"\xce\xfa\xed\xfe" | b"\xcf\xfa\xed\xfe" => {
                return bytes[12..16] == 1u32.to_le_bytes();
            }
            _ => {}
        }
    }
    valid_coff(bytes)
}

/// Accepts a plain COFF object (no optional header) or a complete bigobj header.
fn valid_coff(bytes: &[u8]) -> bool {
    if bytes.len() >= 20 {
        let machine = u16::from_le_bytes([bytes[0], bytes[1]]);
        let sections = u16::from_le_bytes([bytes[2], bytes[3]]);
        let optional_size = u16::from_le_bytes([bytes[16], bytes[17]]);
        if supported_coff_machine(machine) && sections > 0 && optional_size == 0 {
            return true;
        }
    }
    // Microsoft's extended bigobj format: validate its complete signature,
    // version, architecture, and nonzero section count (not merely Sig1/Sig2).
    if bytes.len() >= HEADER_BYTES
        && bytes[..2] == [0, 0]
        && bytes[2..4] == [0xff, 0xff]
        && u16::from_le_bytes([bytes[4], bytes[5]]) >= 2
        && bytes[12..28] == BIGOBJ_CLASS_ID
        && supported_coff_machine(u16::from_le_bytes([bytes[6], bytes[7]]))
        && u32::from_le_bytes(bytes[44..48].try_into().unwrap()) > 0
    {
        return true;
    }
    false
}

fn supported_coff_machine(machine: u16) -> bool {
    matches!(
        machine,
        0x014c | 0x01c0 | 0x01c2 | 0x01c4 | 0x8664 | 0xaa64 | 0x0200 | 0x5032 | 0x5064
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn first_makefile_shadows_other_names_and_ancestor_rules() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let obj = root.join("obj");
        fs::create_dir_all(obj.join("src")).unwrap();
        let output = obj.join("unit.o");
        let mut header = [0; 20];
        header[..2].copy_from_slice(&0x8664u16.to_le_bytes());
        header[2..4].copy_from_slice(&1u16.to_le_bytes());
        fs::write(&output, header).unwrap();
        fs::write(obj.join("src/unit.c"), "").unwrap();
        fs::write(root.join("Makefile"), "obj/unit.o: obj/src/unit.c\n").unwrap();
        fs::write(obj.join("Makefile"), "unit.o: src/unit.c\n").unwrap();
        fs::write(obj.join("GNUmakefile"), "").unwrap();

        assert!(!generated_object(&output, root));
        fs::remove_file(obj.join("GNUmakefile")).unwrap();
        assert!(generated_object(&output, root));
    }

    #[test]
    fn an_object_below_the_makefile_needs_the_dependencies_that_name_its_source() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("src/.deps")).unwrap();
        fs::write(root.join("Makefile"), "").unwrap();
        let output = root.join("src/lib_la-unit.o");
        let mut elf = [0; 20];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        elf[16..18].copy_from_slice(&1u16.to_le_bytes());
        fs::write(&output, elf).unwrap();
        fs::write(root.join("src/unit.c"), "").unwrap();
        fs::write(root.join("src/lib_la-unit.c"), "").unwrap();
        assert!(!generated_object(&output, root));
        let other = root.join("src/lib_la-unit.obj");
        fs::write(&other, elf).unwrap();
        fs::write(
            root.join("src/lib_la-unit.d"),
            "src/lib_la-unit.o: src/unit.c",
        )
        .unwrap();
        assert!(generated_object(&output, root) && !generated_object(&other, root));
        fs::remove_file(root.join("src/lib_la-unit.d")).unwrap();
        let deps = root.join("src/.deps/lib_la-unit.Plo");
        for (text, expected) in [
            ("src/lib_la-unit.lo: src/unit.c /usr/include/a.h\n", true),
            ("src/lib_la-unit.lo: \\\n src/unit.c a.h\n", true),
            ("# dummy\n", false),
            ("src/other.lo: src/unit.c\n", false),
            ("src/lib_la-unit.lo: src/other.c\n", false),
            ("src/lib_la-unit.lo: src/gone/unit.c\n", false),
            ("src/lib_la-unit.lo: ../src/unit.c\n", false),
        ] {
            fs::write(&deps, text).unwrap();
            assert_eq!(generated_object(&output, root), expected, "{text}");
        }
    }

    #[test]
    fn recognizes_relocatable_elf_and_macho_but_not_images_or_libraries() {
        let mut elf = [0; 20];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        elf[16..18].copy_from_slice(&1u16.to_le_bytes());
        assert!(valid_relocatable_header(&elf));
        elf[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN
        assert!(!valid_relocatable_header(&elf));

        let mut macho = [0; 16];
        macho[..4].copy_from_slice(b"\xce\xfa\xed\xfe");
        macho[12..16].copy_from_slice(&1u32.to_le_bytes()); // MH_OBJECT
        assert!(valid_relocatable_header(&macho));
        macho[12..16].copy_from_slice(&6u32.to_le_bytes()); // MH_DYLIB
        assert!(!valid_relocatable_header(&macho));
    }

    #[test]
    fn coff_requires_object_header_not_pe_and_bigobj_requires_class_id() {
        let mut coff = [0; 20];
        coff[..2].copy_from_slice(&0x8664u16.to_le_bytes());
        coff[2..4].copy_from_slice(&1u16.to_le_bytes());
        assert!(valid_coff(&coff));
        coff[16..18].copy_from_slice(&0x00f0u16.to_le_bytes());
        assert!(!valid_coff(&coff));

        let mut big = [0; HEADER_BYTES];
        big[2..4].copy_from_slice(&[0xff, 0xff]);
        big[4..6].copy_from_slice(&2u16.to_le_bytes());
        big[6..8].copy_from_slice(&0x8664u16.to_le_bytes());
        big[12..28].copy_from_slice(&BIGOBJ_CLASS_ID);
        big[44..48].copy_from_slice(&1u32.to_le_bytes());
        assert!(valid_coff(&big));
        big[12] ^= 1;
        assert!(!valid_coff(&big));
    }
}
