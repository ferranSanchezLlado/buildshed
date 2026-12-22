//! Components that the ESP-IDF component manager downloaded.
use super::{Context, Match, file, lower_hex, read_json, read_text};
use crate::{fs::open_regular, protection::Protection};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs, io, path::Path};

const HASH: &str = ".component_hash";
const CHECKSUMS: &str = "CHECKSUMS.json";

/// Matches one `managed_components/<name>` that `dependencies.lock` pins by its
/// hash. It stays if a file differs from the checksums that came with it.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&["managed_components"])?;
    if !file(ctx.output, HASH) || !file(ctx.output, CHECKSUMS) {
        return None;
    }
    let hash = read_text(&ctx.output.join(HASH), 64)?;
    let lock = read_text(&project.join("dependencies.lock"), 1024 * 1024)?;
    let pinned = |line: &str| line.trim_start().strip_prefix("component_hash: ") == Some(&hash);
    if !lower_hex(hash.as_bytes(), 64) || !lock.lines().any(pinned) {
        return None;
    }
    let json = read_json(&ctx.output.join(CHECKSUMS), 16 * 1024 * 1024)?;
    let files = json.get("files")?.as_array()?.iter();
    let sums = files
        .map(|file| Some((file.get("path")?.as_str()?, file.get("hash")?.as_str()?)))
        .collect::<Option<HashMap<_, _>>>()?;
    let modified = !unmodified(ctx.output, "", &sums).unwrap_or(false);
    Some(Match::cache("idf.py reconfigure").protected_if(modified, Protection::ModifiedDependency))
}

/// Whether every file below `dir`, which is `prefix` in the component, has its checksum.
fn unmodified(dir: &Path, prefix: &str, sums: &HashMap<&str, &str>) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        let same = if entry.file_type()?.is_dir() {
            unmodified(&entry.path(), &format!("{name}/"), sums)?
        } else if name == HASH || name == CHECKSUMS {
            true
        } else if let Some(sum) = sums.get(name.as_str()) {
            let mut hash = Sha256::new();
            io::copy(&mut open_regular(&entry.path())?, &mut hash)?;
            format!("{:x}", hash.finalize()) == *sum
        } else {
            false
        };
        if !same {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_component_goes_only_as_it_was_downloaded() {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("managed_components/espressif__led");
        fs::create_dir_all(output.join("src")).unwrap();
        let hash = "e1".repeat(32);
        let lock = root.path().join("dependencies.lock");
        fs::write(&lock, format!("    component_hash: {hash}\n")).unwrap();
        fs::write(output.join(HASH), &hash).unwrap();
        let source = output.join("src/led.c");
        fs::write(&source, "int led;").unwrap();
        let sum = format!("{:x}", Sha256::digest("int led;"));
        let sums = serde_json::json!({"files": [{"path": "src/led.c", "size": 8, "hash": sum}]});
        fs::write(output.join(CHECKSUMS), sums.to_string()).unwrap();
        let found = || {
            super::super::recognize(&output, root.path())
                .unwrap()
                .map(|found| found.rule.protection)
        };
        let modified = Some(Some(Protection::ModifiedDependency));
        assert_eq!(found(), Some(None));
        fs::write(output.join("notes.txt"), "").unwrap();
        assert_eq!(found(), modified);
        fs::remove_file(output.join("notes.txt")).unwrap();
        fs::write(&source, "int LED;").unwrap();
        assert_eq!(found(), modified);
        fs::write(&lock, "").unwrap();
        assert_eq!(found(), None);
    }
}
