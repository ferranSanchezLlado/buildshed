//! What Xcode, Visual Studio and Visual C++ keep between builds.
use crate::{
    protection::Protection,
    rules::{
        Context, Match, ancestors_in_scope, any, digits, directory, file::read_prefix, holds,
        read_text,
    },
};
use std::{ffi::OsStr, fs, path::Path};

/// Matches what Xcode derives from a project in a directory of any name, but not its
/// `SourcePackages`, which need the network, or its logs:
///
/// ```text
/// DerivedData/info.plist, Build, Index.noindex, ModuleCache.noindex   or
/// DerivedData/App/info.plist, Build, Index.noindex   and   DerivedData/ModuleCache.noindex
/// ```
///
/// The `DerivedData` in the user's home stays.
pub(crate) fn xcode(ctx: &Context<'_>) -> Option<Match> {
    let shared = [
        "CompilationCache.noindex",
        "ModuleCache",
        "ModuleCache.noindex",
        "SDKStatCaches.noindex",
    ]
    .contains(&ctx.name);
    if !shared && !matches!(ctx.name, "Build" | "Index" | "Index.noindex") {
        return None;
    }
    let derived = |dir: &Path| derives_from_project(dir, ctx.scope);
    let sibling = || {
        let mut dirs = fs::read_dir(ctx.parent).into_iter().flatten().flatten();
        dirs.any(|dir| derived(&dir.path()))
    };
    let home = Path::new("Library/Developer/Xcode/DerivedData");
    if !derived(ctx.parent) && !(shared && sibling())
        || ctx.output.ancestors().any(|dir| dir.ends_with(home))
    {
        return None;
    }
    // Named after the configuration and, but for macOS, the platform. What was built for
    // the simulator cannot have been shipped.
    let disposable = |name: &OsStr| {
        name.to_str()
            .is_some_and(|name| name.starts_with("Debug") || name.ends_with("simulator"))
    };
    let released = fs::read_dir(ctx.output.join("Products")).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_dir()) && !disposable(&entry.file_name())
        })
    }) || any(ctx.output, &["*.xcarchive/", "*.ipa"]);
    Some(Match::build("rebuild the Xcode project").protected_if(released, Protection::ReleaseBuild))
}

/// Whether the `info.plist` that Xcode writes into `dir` names a project or workspace that
/// lies above. Recorded with an absolute path, so only the last names count: Capacitor
/// has `ios/App/App.xcworkspace` for `ios/DerivedData/<device>`.
fn derives_from_project(dir: &Path, scope: &Path) -> bool {
    let project = || {
        let text = read_text(&dir.join("info.plist"), 4096)?;
        let (_, value) = text.split_once("<key>WorkspacePath</key>")?;
        let path = Path::new(value.split_once("<string>")?.1.split_once("</string>")?.0);
        let name = path.file_name()?.to_str()?;
        if !name.ends_with(".xcodeproj") && !name.ends_with(".xcworkspace") {
            return None;
        }
        let parent = path.parent()?.file_name().and_then(OsStr::to_str);
        let nested = parent.map(|parent| format!("{parent}/{name}"));
        let is_project = |dir: &Path| {
            directory(dir, name) || nested.as_ref().is_some_and(|path| directory(dir, path))
        };
        ancestors_in_scope(dir, scope).any(is_project).then_some(())
    };
    project().is_some()
}

/// Matches what IntelliSense compiled, `ipch` in `.vs/<solution>/<version>` or, before
/// Visual Studio 2017, beside the solution, and the search index in `.vs/<solution>`. The
/// rest of `.vs` holds breakpoints and layouts.
pub(crate) fn visual_studio(ctx: &Context<'_>) -> Option<Match> {
    let kind = match ctx.name {
        "ipch" => "ipch",
        "FileContentIndex" => "vsidx",
        _ => return None,
    };
    let own = |path: &Path| path.extension() == Some(OsStr::new(kind));
    let foreign = |path: &Path| !own(path) && !path.ends_with("read.lock");
    (holds(ctx.output, own, u8::MAX) && !holds(ctx.output, foreign, u8::MAX))
        .then(|| Match::cache("open the solution in Visual Studio again"))
}

/// Whether `path` is what the Visual C++ compiler leaves for the linker and its own next
/// run. MSBuild's `<project>.lastbuildstate` marks the directory for that, where the
/// program may lie too, and libraries that it needs: those stay. MSBuild compiles again
/// whatever lacks an output.
pub(crate) fn visual_cpp(path: &Path, scope: &Path) -> bool {
    let part = |part: Option<&OsStr>| part.and_then(OsStr::to_str).unwrap_or_default().to_owned();
    let (stem, kind) = (part(path.file_stem()), part(path.extension()));
    let intermediate = match kind.as_str() {
        "pch" | "ilk" | "iobj" | "ipdb" => true,
        // `vc143.pdb` is the compiler's. `App.pdb` is that of the program, and `App.idb` may
        // be someone's work in IDA.
        "pdb" | "idb" => stem.strip_prefix("vc").is_some_and(digits),
        // Not a 3D model, which is text.
        "obj" => read_prefix(path, 20).is_some_and(|start| start.contains(&0)),
        _ => false,
    };
    let state = ["*.tlog/*.lastbuildstate", "*.lastbuildstate"];
    intermediate
        && path.parent().is_some_and(|dir| {
            any(dir, &state) && ancestors_in_scope(dir, scope).any(|dir| any(dir, &["*.vcxproj"]))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::tests::{matched, write};

    /// As Xcode 10 to 26 write it.
    fn plist(path: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\
             \t<key>LastAccessedDate</key>\n\t<date>2018-11-09T06:24:20Z</date>\n\
             \t<key>WorkspacePath</key>\n\t<string>{path}</string>\n</dict>\n</plist>\n"
        )
    }

    #[test]
    fn derived_data_names_a_project_above_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let found = |path: &str| matched(&root.join(path), root).map(|rule| rule.protection);
        write(
            &root.join("ios/App/App.xcworkspace/contents.xcworkspacedata"),
            "",
        );
        write(
            &root.join("ios/DerivedData/App/Build/Products/Debug-iphoneos/a"),
            "",
        );
        write(&root.join("ios/DerivedData/ModuleCache.noindex/a.pcm"), "");
        assert_eq!(found("ios/DerivedData/App/Build"), None);
        let info = root.join("ios/DerivedData/App/info.plist");
        for (path, expected) in [
            ("/Users/me/ios/Other.xcworkspace", None),
            ("/Users/me/ios/App", None),
            ("/Users/me/old/ios/App/App.xcworkspace", Some(None)),
        ] {
            write(&info, plist(path));
            assert_eq!(found("ios/DerivedData/App/Build"), expected, "{path}");
            assert_eq!(
                found("ios/DerivedData/ModuleCache.noindex"),
                expected,
                "{path}"
            );
        }
        for kept in [
            "ios/DerivedData/Build",
            "ios/DerivedData/App",
            "ios/DerivedData/App/Logs",
        ] {
            fs::create_dir_all(root.join(kept)).unwrap();
            assert_eq!(found(kept), None, "{kept}");
        }
        for (products, protection) in [
            ("Release-iphonesimulator", None),
            ("Release-iphoneos", Some(Protection::ReleaseBuild)),
        ] {
            write(
                &root
                    .join("ios/DerivedData/App/Build/Products")
                    .join(products)
                    .join("a"),
                "",
            );
            assert_eq!(
                found("ios/DerivedData/App/Build"),
                Some(protection),
                "{products}"
            );
        }
        fs::remove_dir_all(root.join("ios/DerivedData/App/Build/Products")).unwrap();
        fs::create_dir(root.join("ios/DerivedData/App/Build/App.xcarchive")).unwrap();
        let kept = Some(Some(Protection::ReleaseBuild));
        assert_eq!(found("ios/DerivedData/App/Build"), kept);
        let home = root.join("Library/Developer/Xcode/DerivedData/App");
        write(
            &home.join("info.plist"),
            plist("/Users/me/App/App.xcworkspace"),
        );
        write(
            &root.join("App/App.xcworkspace/contents.xcworkspacedata"),
            "",
        );
        write(&home.join("Build/a"), "");
        assert_eq!(matched(&home.join("Build"), root), None);
    }

    #[test]
    fn only_the_indexes_of_visual_studio_match() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let found = |path: &str| matched(&root.join(path), root).is_some();
        write(&root.join(".vs/App/v17/.suo"), "");
        for (output, file) in [
            (".vs/App/v17/ipch", "AutoPCH/1f3f/MAIN.ipch"),
            ("ipch", "app-8478cb2f/app-3a15049b.ipch"),
            (".vs/App/FileContentIndex", "c0ff.vsidx"),
        ] {
            fs::create_dir_all(root.join(output)).unwrap();
            assert!(!found(output));
            write(&root.join(output).join(file), "");
            assert!(found(output) && !found(".vs/App/v17") && !found(".vs"));
            write(&root.join(output).join("notes.txt"), "");
            assert!(!found(output));
        }
    }

    #[test]
    fn visual_cpp_keeps_programs_and_what_lies_beside_them() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("x64/Debug");
        let coff = [
            0x64, 0x86, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        write(&dir.join("main.obj"), coff);
        write(&dir.join("cube.obj"), "# Blender\no Cube\nv 1.0 1.0 -1.0\n");
        let intermediate = ["main.obj", "App.pch", "App.ilk", "vc143.idb", "vc143.pdb"];
        let kept = [
            "cube.obj",
            "App.exe",
            "App.pdb",
            "App.idb",
            "vcpkg.pdb",
            "SDL2.dll",
        ];
        let matches = |name: &str| visual_cpp(&dir.join(name), root);
        assert!(!matches("App.pch"));
        write(
            &dir.join("App.tlog/App.lastbuildstate"),
            "Debug|x64|C:\\App\\|\n",
        );
        assert!(!matches("App.pch"));
        write(&root.join("App.vcxproj"), "");
        assert!(intermediate.into_iter().all(matches));
        assert!(!kept.into_iter().any(matches));
    }
}
