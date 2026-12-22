use crate::common::{candidates, write};
use std::{fs, path::Path};

/// An output, its manifest, and what real builds leave in the output.
const OUTPUTS: &[(&str, &str, &[&str])] = &[(
    "dist-newstyle",
    "splitmix.cabal",
    &["cache/plan.json", "cache/compiler"],
)];

#[test]
fn real_layouts_match_only_beside_their_manifest() {
    for &(output, manifest, files) in OUTPUTS {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join(manifest), "");
        for file in files {
            let (file, text) = file.split_once('=').unwrap_or((file, ""));
            write(&root.join(output).join(file), text);
        }
        assert_eq!(candidates(root), [Path::new(output)], "{manifest}");
        fs::rename(root.join(manifest), root.join("other.txt")).unwrap();
        assert!(candidates(root).is_empty(), "{output}");
    }
}
