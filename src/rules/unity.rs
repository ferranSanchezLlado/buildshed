//! What the Unity editor derives from a project's assets.
use super::{Context, Match, all, directory, file, holds, jvm::is_android_release, read_text};
use crate::{fs::open_regular, protection::Protection};
use std::{io::Read, path::Path};

/// Matches a project's `Library`, by the asset databases of Unity 2019.3 and
/// later. Kept while the editor has the project open; on Windows, the databases
/// may not be readable then.
///
/// Android builds run Gradle inside it, and may leave a release there.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    if ctx.name != "Library" || !all(ctx.parent, &["Assets/", "Packages/manifest.json"]) {
        return None;
    }
    let version = "ProjectSettings/ProjectVersion.txt";
    let version = directory(ctx.parent, "ProjectSettings")
        .then(|| read_text(&ctx.parent.join(version), 4096))??;
    let open = file(ctx.parent, "Temp/UnityLockfile");
    (version.starts_with("m_EditorVersion:")
        && (open
            || ["ArtifactDB", "SourceAssetDB"]
                .iter()
                .all(|name| lmdb(&ctx.output.join(name)))))
    .then(|| {
        let released = holds(&ctx.output.join("Bee"), is_android_release, u8::MAX);
        Match::cache("open the project in Unity, which imports every asset again (can take hours)")
            .protected_if(released, Protection::ReleaseBuild)
            .protected_if(open, Protection::OpenInEditor)
    })
}

/// Tests for the first page of an LMDB database: its magic follows the page header.
fn lmdb(path: &Path) -> bool {
    let mut start = [0; 20];
    open_regular(path).is_ok_and(|mut file| file.read_exact(&mut start).is_ok())
        && start[16..] == 0xBEEF_C0DE_u32.to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::Protection;
    use std::{fs, path::Path};

    #[test]
    fn a_library_needs_a_closed_project_and_both_databases() {
        let root = tempfile::tempdir().unwrap();
        let write = |path: &str, contents: &[u8]| {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        };
        // The first bytes of a database that Unity 2021.3 wrote.
        let database = b"\0\0\0\0\0\0\0\0\0\0\x08\0\0\0\0\0\xde\xc0\xef\xbe\x01\0\0\0";
        let found = |project: &Path| {
            crate::rules::recognize(&project.join("Library"), project)
                .unwrap()
                .map(|found| found.rule.protection)
        };
        write("Assets/icon.png", b"");
        write("Packages/manifest.json", b"{}");
        write(
            "ProjectSettings/ProjectVersion.txt",
            b"m_EditorVersion: 2021.3.16f1\n",
        );
        write("Library/ArtifactDB", database);
        write(
            "Library/SourceAssetDB",
            b"version https://git-lfs.github.com/spec/v1\n",
        );
        assert_eq!(found(root.path()), None);
        write("Library/SourceAssetDB", database);
        assert_eq!(found(root.path()), Some(None));
        write("Temp/UnityLockfile", b"");
        assert_eq!(found(root.path()), Some(Some(Protection::OpenInEditor)));
        fs::remove_dir_all(root.path().join("Temp")).unwrap();
        let gradle = "Library/Bee/Android/Prj/IL2CPP/Gradle/launcher/build/outputs";
        write(&format!("{gradle}/mapping/release/mapping.txt"), b"");
        assert_eq!(found(root.path()), Some(Some(Protection::ReleaseBuild)));
    }
}
