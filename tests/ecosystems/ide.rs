use crate::common::{candidates, write};
use std::{os::unix::fs::symlink, path::Path};
use tempfile::tempdir;

#[test]
fn symlinked_signature_evidence_is_rejected() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let state = root.join("obj/Debug/App.tlog/App.lastbuildstate");
    write(&root.join("App.vcxproj"), "");
    write(&root.join("elsewhere/state"), "");
    write(&root.join("obj/Debug/App.pch"), "");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    symlink(root.join("elsewhere/state"), &state).unwrap();
    assert!(candidates(root).is_empty());
    std::fs::remove_file(&state).unwrap();
    write(&state, "");
    assert_eq!(candidates(root), [Path::new("obj/Debug/App.pch")]);
}
