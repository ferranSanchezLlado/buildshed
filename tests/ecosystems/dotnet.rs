use crate::common::{candidates, run_ok, scan_json, set_modified, write};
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

fn after(seconds: u64) -> SystemTime {
    SystemTime::now() + Duration::from_secs(seconds)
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
    set_modified(&debug.join("App.dll"), after(60));
    set_modified(&root.join(OBJ), after(120));
    let loaded = ["App.AssemblyInfo.cs", "notes.json"].map(|name| root.join("obj").join(name));
    for file in &loaded {
        write(file, "");
        set_modified(file, after(120));
    }
    kept("changed after the build");
    for file in loaded {
        fs::remove_file(file).unwrap();
    }
    let (original, copy) = (
        root.join("appsettings.json"),
        debug.join("appsettings.json"),
    );
    write(&copy, "[]");
    set_modified(&copy, fs::metadata(original).unwrap().modified().unwrap());
    kept("differs at the same size and time");
    fs::rename(root.join("App.csproj"), root.join("Other.csproj")).unwrap();
    kept("list of another project");

    // What test packages copy after the build.
    write(&debug.join("App.deps.json"), "{}");
    write(&debug.join("xunit.v3.runner.utility.netcore.dll"), "");
    let coverage = debug.join("CoverletSourceRootsMapping_App");
    write(&coverage, "");
    set_modified(&coverage, after(60));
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
    set_modified(&library, SystemTime::UNIX_EPOCH);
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

#[test]
fn a_framework_project_loses_its_obj_and_the_packages_that_nuget_org_signed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let line = "Project(\"{FAE0}\") = \"App\", \"src\\App\\App.csproj\", \"{1111}\"\r\n";
    write(&root.join("App.sln"), line);
    write(&root.join("src/App/App.csproj"), "<Project />");
    let config = root.join("src/App/packages.config");
    let package = "<package id=\"dapper\" version=\"1.50.2\" targetFramework=\"net45\" />";
    write(&config, format!("<packages>\r\n  {package}\r\n</packages>"));
    let list = root.join("src/App/obj/x86/Debug/App.csproj.FileListAbsolute.txt");
    write(&list, "C:\\old\\src\\App\\obj\\x86\\Debug\\App.exe\r\n");
    let signature = b"\x30\x82https://api.nuget.org/v3/index.json\x30";
    for package in ["Dapper.1.50.2", "Dapper.1.42.0", "repositories"] {
        let dir = root.join("packages").join(package);
        write(&dir.join(package).with_added_extension("nupkg"), "PK");
        write(&dir.join(".signature.p7s"), signature);
    }
    let package = Path::new("packages/Dapper.1.50.2");
    let obj = Path::new("src/App/obj");
    assert_eq!(candidates(root), [package, obj]);
    let website = root.join("src/App/obj/x86/Release/Package/App.zip");
    write(&website, "PK");
    assert_eq!(candidates(root), [package]);
    fs::remove_file(website).unwrap();
    // Signed by a company for its own feed, or without a signature, as before 2018.
    write(&root.join(package).join(".signature.p7s"), b"\x30\x82");
    assert_eq!(candidates(root), [obj]);
    fs::remove_file(root.join(package).join(".signature.p7s")).unwrap();
    assert_eq!(candidates(root), [obj]);
    fs::rename(
        &list,
        list.with_file_name("Other.csproj.FileListAbsolute.txt"),
    )
    .unwrap();
    assert!(candidates(root).is_empty());
}
