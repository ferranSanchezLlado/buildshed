//! Assets that the Godot 4 editor imported.
use super::{Context, Match, begins_with, file, lower_hex};
use crate::fs::list::{Entry, list};

/// Matches `.godot/imported`, never the rest of `.godot`, which holds export
/// credentials and the state of the editor.
///
/// Godot names each file `<asset>-<MD5 of its path>.<extension>`, and records in
/// an `.md5` beside it what it was made from. Any other entry keeps the directory.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&[".godot"])?;
    if ctx.name != "imported" || !file(project, "project.godot") {
        return None;
    }
    let imported = |entry: &Entry| {
        let name = entry.name.to_str()?;
        let (asset, rest) = name.rsplit_once('-')?;
        let (hash, _) = rest.split_once('.')?;
        let record = ctx.output.join(format!("{asset}-{hash}.md5"));
        let is_file = entry.metadata.as_ref().ok()?.kind.is_file();
        Some(is_file && lower_hex(hash.as_bytes(), 32) && begins_with(&record, b"source_md5=\""))
    };
    let entries = list(ctx.output).ok()?;
    (!entries.is_empty() && entries.iter().all(|entry| imported(entry) == Some(true))).then(|| {
        Match::build("godot --headless --import (before Godot 4.3: open the project in the editor)")
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    #[test]
    fn imported_assets_go_without_the_rest_of_the_editor_state() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join(".godot");
        let output = state.join("imported");
        fs::create_dir_all(&output).unwrap();
        fs::write(root.path().join("project.godot"), "").unwrap();
        fs::write(state.join("export_credentials.cfg"), "").unwrap();
        let asset = output.join("icon.png-487276ed1e3a0c39cad0279d744ee560");
        let found = |output| {
            let found = crate::rules::recognize(output, root.path()).unwrap();
            found.is_some()
        };
        fs::write(asset.with_added_extension("ctex"), "").unwrap();
        assert!(!found(&output));
        fs::write(asset.with_added_extension("md5"), "source_md5=\"bd9f\"\n").unwrap();
        assert!(found(&output));
        assert!(!found(&state));
        let unrelated = format!("backup-{}.zip", "0".repeat(32));
        for foreign in ["hand-painted.png", &unrelated] {
            fs::write(output.join(foreign), "").unwrap();
            assert!(!found(&output), "{foreign}");
            fs::remove_file(output.join(foreign)).unwrap();
        }
        fs::create_dir(asset.with_added_extension("d")).unwrap();
        assert!(!found(&output));
    }
}
