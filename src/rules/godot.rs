//! Assets that the Godot 4 editor imported.
use super::{Context, Match, file, lower_hex, read_text};
use std::path::Path;

/// Matches `.godot/imported`, never the rest of `.godot`, which holds export
/// credentials and the state of the editor.
///
/// Godot names each file `<asset>-<MD5 of its path>.<extension>`, and records in
/// an `.md5` beside it what it was made from. Any other file keeps the directory.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&[".godot"])?;
    (ctx.name == "imported" && file(project, "project.godot") && imported(ctx.output)?)
        .then(|| Match::build("godot --headless --import"))
}

fn imported(output: &Path) -> Option<bool> {
    let mut recorded = false;
    for entry in std::fs::read_dir(output).ok()? {
        let name = entry.ok()?.file_name().into_string().ok()?;
        let (hash, extension) = name.rsplit_once('-')?.1.split_once('.')?;
        if !lower_hex(hash.as_bytes(), 32) {
            return None;
        }
        recorded = recorded
            || extension == "md5"
                && read_text(&output.join(&name), 1024)
                    .is_some_and(|text| text.starts_with("source_md5=\""));
    }
    Some(recorded)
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
        fs::write(output.join("hand-painted.png"), "").unwrap();
        assert!(!found(&output));
    }
}
