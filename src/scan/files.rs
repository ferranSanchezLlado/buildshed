//! Evidence-based recognition of individual compiler outputs.

use std::{io::Read, path::Path};

use super::build_files::regular;

const HEADER_BYTES: usize = 56;
const SOURCE_EXTENSIONS: &[&str] = &["c", "cc", "cpp", "cxx", "m", "mm"];
const MAKEFILES: &[&str] = &["GNUmakefile", "makefile", "Makefile"];
const OTHER_BUILD_FILES: &[&str] = &["CMakeLists.txt", "meson.build", "SConstruct", "build.ninja"];
const BIGOBJ_CLASS_ID: [u8; 16] = [
    0xc7, 0xa1, 0xba, 0xd1, 0xee, 0xba, 0xa9, 0x4b, 0xaf, 0x20, 0xfa, 0xf6, 0x6a, 0xa4, 0xdc, 0xb8,
];

/// True for a regular relocatable object whose same-stem source and build
/// description make the generated-file interpretation credible.
pub(super) fn generated_object(path: &Path, scope: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    if !matches!(ext, "o" | "obj") {
        return false;
    }

    // Open without following a final symlink, then inspect only a fixed-size
    // header through this descriptor. The metadata check also rejects devices
    // and other non-regular objects.
    let Ok(mut file) = crate::file_io::open_regular(path) else {
        return false;
    };
    let mut header = [0; HEADER_BYTES];
    let mut count = 0;
    while count < header.len() {
        match file.read(&mut header[count..]) {
            Ok(0) => break,
            Ok(read) => count += read,
            Err(_) => return false,
        }
    }
    if !valid_relocatable_header(&header[..count]) {
        return false;
    }

    let Some(parent) = path.parent() else {
        return false;
    };
    let mut sibling = path.to_owned();
    let source = SOURCE_EXTENSIONS.iter().any(|extension| {
        sibling.set_extension(extension);
        regular(&sibling)
    });
    if source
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
        return literal_make_rule(&makefile, owner, path);
    }
    false
}

fn literal_make_rule(makefile: &Path, owner: &Path, output: &Path) -> bool {
    let Some(bytes) = crate::file_io::read_regular(makefile, 128 * 1024) else {
        return false;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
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
            Path::new(target.trim_end()) == relative
                && prerequisites.split_whitespace().any(|word| {
                    let path = Path::new(word);
                    path.components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))
                        && path.file_stem() == output.file_stem()
                        && path
                            .extension()
                            .and_then(|s| s.to_str())
                            .is_some_and(|ext| SOURCE_EXTENSIONS.contains(&ext))
                        && crate::rules::regular_relative(owner, path)
                })
        })
}

fn valid_relocatable_header(bytes: &[u8]) -> bool {
    if bytes.len() >= 20 && bytes.starts_with(b"\x7fELF") {
        let endian = match bytes[5] {
            1 => true,
            2 => false,
            _ => return false,
        };
        let kind = if endian {
            u16::from_le_bytes([bytes[16], bytes[17]])
        } else {
            u16::from_be_bytes([bytes[16], bytes[17]])
        };
        return kind == 1; // ET_REL, not executable, shared object, or core.
    }
    if bytes.len() >= 16 {
        let magic = &bytes[..4];
        let endian = match magic {
            b"\xfe\xed\xfa\xce" | b"\xfe\xed\xfa\xcf" => false,
            b"\xce\xfa\xed\xfe" | b"\xcf\xfa\xed\xfe" => true,
            _ => false,
        };
        if endian {
            let kind = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
            return kind == 1; // MH_OBJECT
        } else if matches!(magic, b"\xfe\xed\xfa\xce" | b"\xfe\xed\xfa\xcf") {
            let kind = u32::from_be_bytes(bytes[12..16].try_into().unwrap());
            return kind == 1;
        }
    }
    valid_coff(bytes)
}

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
