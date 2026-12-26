use crate::common::{candidates, clean, git, run_ok, set_modified, write};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

#[test]
fn mix_builds_are_app_scoped_not_shared_build_root_candidates() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("mix.exs"),
        "defmodule Example.MixProject do end",
    )
    .unwrap();
    let app = root.path().join("_build/dev/lib/example");
    fs::create_dir_all(app.join(".mix")).unwrap();
    fs::create_dir_all(app.join("ebin")).unwrap();
    fs::write(app.join(".mix/compile.elixir"), "manifest").unwrap();
    fs::write(app.join("ebin/example.app"), "application descriptor").unwrap();
    fs::write(app.join("ebin/Elixir.Example.beam"), b"FOR1\0\0\0\0BEAM").unwrap();

    clean(root.path());
    assert!(!app.exists());
    assert!(root.path().join("_build").is_dir());
}

#[test]
fn hex_packages_go_if_they_are_the_locked_ones_and_unedited() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let sum = "77515cc10af06645abbfb5e6ad7a3e9714f805ae118fa1a70205f80d2d70fe73";
    let lock = format!(
        "%{{\n  \"plug\": {{:hex, :plug, \"2.0.0\", \"{sum}\", [:mix], [], \"hexpm\"}},\n  \
         \"heroicons\": {{:git, \"https://example.org\", \"{sum}\", []}},\n}}\n"
    );
    write(&root.join("mix.exs"), "");
    write(&root.join("mix.lock"), &lock);
    for package in ["plug", "heroicons", "local"] {
        write(&root.join("deps").join(package).join("mix.exs"), "");
    }
    assert!(candidates(root).is_empty());
    let record = root.join("deps/plug/.hex");
    write(&record, format!("\x01inner_checksumm{sum}w"));
    assert_eq!(candidates(root), [Path::new("deps/plug")]);

    write(&root.join("mix.lock"), lock.replace("7751", "0000"));
    assert!(candidates(root).is_empty());
    write(&root.join("mix.lock"), &lock);
    set_modified(&record, SystemTime::now() - Duration::from_secs(60));
    let report = run_ok("scan", root, &["-v"]);
    let plug = Path::new("deps").join("plug");
    let reason = format!("{plug:?}  [contains a dependency changed since its download]");
    assert!(report.contains(&reason), "{report}");
}

#[test]
fn rebar_cleans_only_modules_reproducible_from_project_sources() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path();
    let ebin = project.join("_build/default/lib/demo/ebin");
    fs::create_dir_all(&ebin).unwrap();
    fs::create_dir(project.join("src")).unwrap();
    fs::write(project.join("rebar.config"), "[] .").unwrap();
    fs::write(ebin.join("demo.app"), "{application,demo,[]}.").unwrap();
    fs::write(project.join("src/demo.app.src"), "{application,demo,[]}.").unwrap();
    fs::write(ebin.join("demo.beam"), b"FOR1\0\0\0\x04BEAM").unwrap();
    clean(project);
    assert!(ebin.exists());
    fs::write(project.join("src/demo.erl"), "-module(demo).").unwrap();
    clean(&project.join("_build"));
    assert!(ebin.exists());
    clean(project);
    assert!(!ebin.exists());
    assert!(project.join("src/demo.erl").is_file());
}

#[test]
fn go_itself_and_its_module_cache_keep_their_vendored_packages() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let vendored = |module: &str| {
        write(&root.join(module).join("go.mod"), "module std\n");
        write(&root.join(module).join("vendor/modules.txt"), "");
    };
    for module in [
        "app",
        "sdk/src",
        "sdk/src/cmd",
        "sdk/src/cmd/compile/internal/ssa/_gen",
        ".go/pkg/mod/example.org/app@v1.0.0",
    ] {
        vendored(module);
    }
    assert_eq!(candidates(root).len(), 5);
    write(&root.join("sdk/src/unsafe/unsafe.go"), "package unsafe\n");
    fs::create_dir_all(root.join(".go/pkg/mod/cache/download")).unwrap();
    assert_eq!(candidates(root), [Path::new("app/vendor")]);
    assert!(candidates(&root.join("sdk/src/cmd")).is_empty());
}

#[test]
fn sphinx_pages_go_unless_executed_notebooks_lie_beside_them() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let pages = "# Sphinx build info version 1\n# This file records";
    let doctrees = b"\x80\x05\x95\0\0\0\0\0\0\0\0\x8c\x12sphinx.environment\x94";
    for docs in ["docs/_build", "manual/build", "notebooks/_build"] {
        write(&root.join(docs).join("html/.buildinfo"), pages);
        write(
            &root.join(docs).join("doctrees/environment.pickle"),
            doctrees,
        );
        write(&root.join(docs).join("latex/manual.pdf"), "");
    }
    // Not from Sphinx.
    write(&root.join("docs/_build/dirhtml/.buildinfo"), "");
    write(&root.join("notebooks/_build/.jupyter_cache/global.db"), "");
    assert!(candidates(root).is_empty());
    for conf in ["docs/conf.py", "manual/source/conf.py", "notebooks/conf.py"] {
        write(&root.join(conf), "");
    }
    clean(root);
    for docs in ["docs/_build", "manual/build"] {
        assert!(!root.join(docs).join("html").exists());
        assert!(!root.join(docs).join("doctrees").exists());
        assert!(root.join(docs).join("latex/manual.pdf").exists());
    }
    assert!(root.join("docs/_build/dirhtml").exists());
    assert!(root.join("notebooks/_build/html").exists());
    assert!(root.join("notebooks/_build/doctrees").exists());
}

/// An ELF file with the build record of the program `package` from `module`.
fn go_program(package: &str, module: &str) -> Vec<u8> {
    let modules = format!("path\t{package}\nmod\t{module}\nbuild\t-compiler=gc\n");
    let mut record = b"\xff Go buildinf:\x08\x02".to_vec();
    record.resize(32, 0);
    record.extend(b"\x08go1.27.5");
    let length = modules.len() + 32;
    record.extend([(length & 0x7f) as u8 | 0x80, (length >> 7) as u8]);
    record.extend([b'0'; 16]);
    record.extend(modules.bytes());
    record.extend([b'0'; 16]);
    let mut elf = b"\x7fELF\x02\x01".to_vec();
    elf.resize(1 << 20, 0);
    elf[0x28] = 64; // section table
    elf[0x3c] = 2; // sections, of which the second holds their names
    elf[0x3e] = 1;
    elf[64..68].copy_from_slice(&1_u32.to_le_bytes());
    elf[64 + 0x18..64 + 0x20].copy_from_slice(&512_u64.to_le_bytes());
    elf[128 + 0x18..128 + 0x20].copy_from_slice(&256_u64.to_le_bytes());
    elf[257..271].copy_from_slice(b".go.buildinfo\0");
    elf[512..512 + record.len()].copy_from_slice(&record);
    elf
}

#[test]
fn go_programs_go_if_built_from_the_module_around_them_and_ignored() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let module = "example.org/app\t(devel)\t";
    let own = go_program("example.org/app/cmd/app", module);
    let test = go_program("example.org/app.test", module);
    write(&root.join("go.mod"), "module example.org/app // the app\n");
    write(&root.join("app_test.go"), "package app\n");
    write(&root.join("cmd/app/main.go"), "package main\n");
    write(&root.join("cmd/untested/main_test.go"), "package main\n");
    write(&root.join("bin/app"), &own);
    write(&root.join("app.test"), &test);
    // Without ignore rules, nothing says that it is not a file of the project.
    assert!(candidates(root).is_empty());
    git(root, &["init"]);
    write(&root.join(".gitignore"), "/bin/\n/*.test\n/dist/\n");
    write(&root.join("tool"), &own);
    write(&root.join("dist/app_linux_arm64/app"), &own);
    let mut damaged = own.clone();
    damaged[512 + 41] -= 1;
    write(&root.join("bin/damaged"), damaged);
    let released = "example.org/app\tv1.2.0\th1:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=";
    for (name, package, module) in [
        ("lint", "example.org/lint", "example.org/lint\t(devel)\t"),
        ("old", "example.org/app/cmd/app", released),
        ("deleted", "example.org/app/cmd/deleted", module),
        ("untested", "example.org/app/cmd/untested", module),
    ] {
        write(&root.join("bin").join(name), go_program(package, module));
    }
    let report = run_ok("scan", root, &[]);
    assert!(report.contains("[go build, ") && report.contains("[go test -c, "));
    let mut found = candidates(root);
    found.sort();
    assert_eq!(found, ["app.test", "bin/app"].map(Path::new));
}
