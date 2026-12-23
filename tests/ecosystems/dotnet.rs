use crate::common::{candidates, run_ok, scan_json, write};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

const OBJ: &str = "obj/project.assets.json";
const LIST: &str = "obj/Debug/net10.0/App.csproj.FileListAbsolute.txt";
const BUILT: &[&str] = &[
    "bin/Debug/net10.0/App.dll",
    "bin/Debug/net10.0/App",
    "bin/Debug/net10.0/appsettings.json",
    "bin/Debug/net10.0/de/Lib.resources.dll",
];

/// A built project whose list says that it was built in `C:\src\App`.
fn project(root: &Path) {
    write(&root.join("App.csproj"), "<Project />");
    write(&root.join("appsettings.json"), "{}");
    for file in BUILT {
        write(&root.join(file), "{}");
    }
    write(&root.join(OBJ), "{}");
    list(root, BUILT);
}

fn list(root: &Path, files: &[&str]) {
    let own = "obj/Debug/net10.0/App.csproj.CoreCompileInputs.cache";
    let line = |file: &&str| format!("C:\\src\\App\\{}\r\n", file.replace('/', "\\"));
    let text: String = files.iter().chain([&own]).map(line).collect();
    write(&root.join(LIST), text);
}

fn set_modified(path: &Path, seconds: u64) {
    let file = fs::File::options().append(true).open(path).unwrap();
    let time = SystemTime::now() + Duration::from_secs(seconds);
    file.set_modified(time).unwrap();
}

#[test]
fn bin_goes_before_the_obj_that_lists_its_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    project(root);
    let total = scan_json(root, &[]).pop().unwrap()["bytes"].to_string();
    // This takes the larger one, `obj`, first.
    let reclaim = format!("--reclaim={total}B");
    for flags in [&[][..], &["--only=dotnet"], &[&reclaim]] {
        project(root);
        assert_eq!(candidates(root).len(), 2);
        run_ok("clean", root, flags);
        assert!(!root.join("bin").exists() && !root.join("obj").exists());
        assert!(root.join("appsettings.json").exists());
    }
    project(root);
    run_ok("clean", root, &["--candidate=obj"]);
    assert!(candidates(root).is_empty());
}

#[test]
fn bin_stays_with_anything_that_a_build_would_not_bring_back() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let debug = root.join("bin/Debug/net10.0");
    let kept = |why: &str| {
        assert_eq!(candidates(root), [Path::new("obj")], "{why}");
        fs::remove_dir_all(root.join("bin")).unwrap();
        project(root);
        assert_eq!(candidates(root).len(), 2);
    };
    project(root);
    write(&debug.join("app.db"), "");
    kept("not listed");
    for shipped in ["bin/Release/App.1.0.0.nupkg", "bin/Release/publish/App.dll"] {
        write(&root.join(shipped), "");
        list(root, &[BUILT, &[shipped]].concat());
        kept(shipped);
    }
    write(&debug.join("appsettings.json"), r#"{"key":1}"#);
    kept("differs from the project's own");
    // A restore, or an editor that loads the project, does not hide an edit.
    set_modified(&debug.join("App.dll"), 60);
    set_modified(&root.join(OBJ), 120);
    let loaded = root.join("obj/Debug/net10.0/App.AssemblyInfo.cs");
    write(&loaded, "");
    set_modified(&loaded, 120);
    kept("changed after the build");
    fs::remove_file(loaded).unwrap();
    write(&debug.join("appsettings.json"), "[]");
    let same = fs::metadata(root.join("appsettings.json")).unwrap();
    let copy = fs::File::options()
        .append(true)
        .open(debug.join("appsettings.json"));
    copy.unwrap()
        .set_modified(same.modified().unwrap())
        .unwrap();
    kept("differs at the same size and time");
    fs::rename(root.join("App.csproj"), root.join("Other.csproj")).unwrap();
    kept("list of another project");

    // What test packages copy after the build.
    write(&debug.join("App.deps.json"), "{}");
    write(&debug.join("xunit.v3.runner.utility.netcore.dll"), "");
    let coverage = debug.join("CoverletSourceRootsMapping_App");
    write(&coverage, "");
    set_modified(&coverage, 60);
    list(root, BUILT);
    assert_eq!(candidates(root).len(), 2);
    for foreign in [
        "xunit.abstractions.dll.bak",
        "CoverletSourceRootsMapping_Other",
        "publish/xunit.abstractions.dll",
    ] {
        write(&debug.join(foreign), "");
        assert_eq!(candidates(root), [Path::new("obj")], "{foreign}");
        fs::remove_file(debug.join(foreign)).unwrap();
    }
}

#[test]
fn artifacts_layout_needs_the_project_in_its_old_place() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = root.join("src/App/App.csproj");
    write(&source, "<Project />");
    let list = "/old/artifacts/bin/App/debug/App.dll\n\
                /old/artifacts/obj/App/debug/App.csproj.CoreCompileInputs.cache\n";
    let obj = root.join("artifacts/obj/App");
    write(&obj.join("debug/App.csproj.FileListAbsolute.txt"), list);
    write(
        &obj.join("project.assets.json"),
        r#"{"project":{"restore":{"projectPath":"/old/src/App/App.csproj",
            "outputPath":"/old/artifacts/obj/App/"}}}"#,
    );
    let library = root.join("artifacts/bin/App/debug/App.dll");
    write(&library, "");
    fs::File::options()
        .append(true)
        .open(library)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH)
        .unwrap();
    write(&root.join("artifacts/package/release/App.1.0.0.nupkg"), "");
    let mut found = candidates(root);
    found.sort();
    assert_eq!(
        found,
        ["artifacts/bin/App", "artifacts/obj/App"].map(Path::new)
    );
    assert!(candidates(&root.join("artifacts")).is_empty());
    fs::rename(&source, root.join("App.csproj")).unwrap();
    assert!(candidates(root).is_empty());
}
