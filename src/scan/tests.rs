//! Discovery and revalidation against real temporary trees.

use crate::{
    fs::EntryMetadata,
    protection::Protection,
    rules::ToolFilter,
    scan::{
        self,
        plan::Candidate,
        scope::Scope,
        walker::{self, Finding},
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

// Fixtures are fresh: tests that expect candidates use an age of zero.
fn age(days: u64) -> Duration {
    Duration::from_secs(days * 86400)
}

fn preview(
    root: &Path,
    large_mib: u64,
    older_than_days: u64,
    compress_level: Option<u8>,
) -> crate::Result<scan::Plan> {
    let options = scan::Options {
        large: large_mib * 1024 * 1024,
        older_than: age(older_than_days),
        verbose: false,
        only: Vec::new(),
        compress_level,
        json: false,
    };
    scan::scan(root, &options, scan::Selection::All)
}

/// Candidates (`None`) and protected paths in discovery order.
fn findings(
    root: &Path,
    older_than_days: u64,
    only: &[&str],
) -> Vec<(PathBuf, Option<Protection>)> {
    let root = root.canonicalize().unwrap();
    let scope = Scope {
        root: root.clone(),
        checkout: None,
        worktrees: Default::default(),
        cutoff: crate::protection::Cutoff::new(age(older_than_days)),
    };
    let only: Vec<String> = only.iter().map(|tool| tool.to_string()).collect();
    let tools = ToolFilter::new(&only);
    let mut found = Vec::new();
    let metadata = EntryMetadata::read(&root).unwrap();
    for finding in walker::discover(&scope, &tools, &metadata, true, None).unwrap() {
        match finding {
            Finding::Candidate(item) => found.push((item.path(&root).to_owned(), None)),
            Finding::Protected { path, reason } => found.push((path, Some(reason))),
            Finding::Compression(_) | Finding::Review { .. } | Finding::Worktree(..) => (),
        }
    }
    found
}

/// Set the modification time of `path` and everything beneath it into the past.
#[cfg(unix)]
fn backdate(path: &Path, days: u64) {
    if path.symlink_metadata().unwrap().is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            backdate(&entry.unwrap().path(), days);
        }
    }
    let time = std::time::SystemTime::now() - age(days);
    fs::File::open(path).unwrap().set_modified(time).unwrap();
}

#[cfg(unix)]
fn touch(path: &Path) {
    let file = fs::File::open(path).unwrap();
    file.set_modified(std::time::SystemTime::now()).unwrap();
}

/// An ignored Cargo target and generated object in a Git repository.
fn target_and_object(root: &Path) {
    git(root, &["init", "-qb", "main"]);
    fs::write(root.join(".gitignore"), "target/\n*.o\n").unwrap();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("target/.rustc_info.json"), "{}").unwrap();
    object_fixture(root);
}

#[cfg(unix)]
#[test]
fn recently_modified_outputs_are_protected_until_old_enough() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    target_and_object(root);
    let fresh = Some(Protection::RecentlyModified);
    assert_eq!(
        findings(root, 1, &[]),
        [("target".into(), fresh), ("unit.o".into(), fresh)]
    );
    assert_eq!(preview(root, 50, 1, None).unwrap().candidates.len(), 0);

    // Only one entry deep inside the tree is recent.
    backdate(&root.join("target"), 2);
    fs::create_dir(root.join("target/debug")).unwrap();
    fs::write(root.join("target/debug/recent"), "").unwrap();
    backdate(&root.join("target/debug"), 2);
    touch(&root.join("target/debug/recent"));
    assert_eq!(findings(root, 1, &[])[0], ("target".into(), fresh));

    backdate(&root.join("target"), 2);
    backdate(&root.join("unit.o"), 2);
    assert_eq!(
        findings(root, 1, &[]),
        [("target".into(), None), ("unit.o".into(), None)]
    );
    preview(root, 50, 1, None).unwrap().delete().unwrap();
    assert!(!root.join("target").exists());
    assert!(!root.join("unit.o").exists());
}

#[cfg(unix)]
#[test]
fn outputs_modified_after_planning_are_not_deleted() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    target_and_object(root);
    backdate(&root.join("target"), 2);
    backdate(&root.join("unit.o"), 2);
    let plan = preview(root, 50, 1, None).unwrap();
    assert_eq!(plan.candidates.len(), 2);
    // Same contents and size; only the modification time is new.
    touch(&root.join("target/.rustc_info.json"));
    let error = plan.delete().unwrap_err().to_string();
    assert!(error.contains("modified within --older-than"), "{error}");
    assert!(root.join("target/.rustc_info.json").exists());
    assert!(root.join("unit.o").exists());

    backdate(&root.join("target"), 2);
    let plan = preview(root, 50, 1, None).unwrap();
    assert_eq!(plan.candidates.len(), 2);
    touch(&root.join("unit.o"));
    assert!(plan.delete().is_err());
    // Directories are applied before files.
    assert!(!root.join("target").exists());
    assert!(root.join("unit.o").exists());
}

#[test]
fn only_selected_tools_become_candidates() {
    let temp = tempfile::tempdir().unwrap();
    let owner = temp.path().join("project");
    let checkout = temp.path().join("external");
    fs::create_dir(&owner).unwrap();
    target_and_object(&owner);
    // A recognized output inside an unselected one is not a cleanup candidate.
    let nested = owner.join("target/ninja");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("build.ninja"), "rule cc\n").unwrap();
    fs::write(nested.join(".ninja_log"), "# ninja log v7\n").unwrap();
    git(&owner, &["add", "-A"]);
    git(
        &owner,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "initial",
        ],
    );
    git(
        &owner,
        &[
            "worktree",
            "add",
            "-qb",
            "topic",
            checkout.to_str().unwrap(),
        ],
    );
    let checkout = checkout.canonicalize().unwrap();
    let candidates = |only: &[&str]| -> Vec<PathBuf> {
        let found = findings(&owner, 0, only);
        assert!(
            found.iter().all(|(_, reason)| reason.is_none()),
            "{found:?}"
        );
        found.into_iter().map(|(path, _)| path).collect()
    };

    let all = [checkout.clone(), "target".into(), "unit.o".into()];
    assert_eq!(candidates(&[]), all);
    assert_eq!(candidates(&["object"]), [PathBuf::from("unit.o")]);
    assert_eq!(candidates(&["ninja"]), Vec::<PathBuf>::new());
    assert_eq!(candidates(&["cargo", "worktree"]), all[..2]);
    assert_eq!(candidates(&["cargo"]), [PathBuf::from("target")]);
    assert_eq!(candidates(&["worktree"]), [checkout]);
}

fn directories(plan: &scan::Plan) -> impl Iterator<Item = &Path> {
    plan.candidates.iter().filter_map(|item| match item {
        Candidate::Directory(item) => Some(item.path.as_path()),
        _ => None,
    })
}

fn file_count(plan: &scan::Plan) -> usize {
    plan.candidates
        .iter()
        .filter(|item| matches!(item, Candidate::File(_)))
        .count()
}

fn git(root: &Path, args: &[&str]) {
    let output = crate::vcs::git(root, args, None).unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn worktree_activity_is_revalidated_after_planning() {
    let temp = tempfile::tempdir().unwrap();
    let owner = temp.path().join("project");
    let checkout = temp.path().join("external");
    fs::create_dir(&owner).unwrap();
    git(&owner, &["init", "-qb", "main"]);
    fs::write(owner.join("tracked"), "source").unwrap();
    git(&owner, &["add", "tracked"]);
    git(
        &owner,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "initial",
        ],
    );
    git(
        &owner,
        &[
            "worktree",
            "add",
            "-qb",
            "topic",
            checkout.to_str().unwrap(),
        ],
    );
    // A tiny non-zero age keeps the check active; zero would disable it.
    let options = scan::Options {
        large: 50 << 20,
        older_than: std::time::Duration::from_nanos(1),
        verbose: false,
        only: Vec::new(),
        compress_level: None,
        json: false,
    };
    let plan = scan::scan(&owner, &options, scan::Selection::All).unwrap();
    assert!(matches!(
        plan.candidates.as_slice(),
        [Candidate::Worktree(_)]
    ));
    fs::File::options()
        .write(true) // Windows needs write access to change timestamps.
        .open(checkout.join(".git"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        .unwrap();
    assert!(plan.delete().is_err());
    assert!(checkout.join("tracked").exists());
}

#[test]
fn submodule_root_scope_is_revalidated_before_deletion() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("library");
    let superproject = temp.path().join("superproject");
    let commit = [
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "initial",
    ];
    for project in [&library, &superproject] {
        fs::create_dir(project).unwrap();
        git(project, &["init", "-qb", "main"]);
        fs::write(project.join(".gitignore"), "target/\n").unwrap();
        fs::write(project.join("Cargo.toml"), "").unwrap();
        git(project, &["add", ".gitignore", "Cargo.toml"]);
        git(project, &commit);
    }
    let library = library.to_str().unwrap();
    git(
        &superproject,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            library,
            "sub",
        ],
    );
    let submodule = superproject.join("sub");
    fs::create_dir(submodule.join("target")).unwrap();
    fs::write(submodule.join("target/.rustc_info.json"), "{}").unwrap();

    let plan = preview(&submodule, 50, 0, None).unwrap();
    assert_eq!(
        directories(&plan).collect::<Vec<_>>(),
        [Path::new("target")]
    );
    // Without its pointer the root is an ordinary directory of the superproject.
    fs::remove_file(submodule.join(".git")).unwrap();
    let error = plan.delete().unwrap_err().to_string();
    assert!(error.contains("Git checkout scope changed"), "{error}");
    assert!(submodule.join("target").exists());
}

fn plan_ignored_targets(root: &Path, projects: &[&str]) -> scan::Plan {
    git(root, &["init", "-q"]);
    fs::write(root.join(".gitignore"), "target/\n").unwrap();
    for project in projects {
        let dir = root.join(project);
        fs::create_dir_all(dir.join("target")).unwrap();
        fs::write(dir.join("Cargo.toml"), "").unwrap();
        fs::write(dir.join("target/.rustc_info.json"), "{}").unwrap();
    }
    let plan = preview(root, 50, 0, None).unwrap();
    assert_eq!(directories(&plan).count(), projects.len());
    plan
}

#[test]
fn node_tool_cache_is_scanned_and_cleaned_without_removing_neighbor_data() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    git(root, &["init", "-q"]);
    fs::write(
        root.join(".gitignore"),
        "node_modules/.cache/webpack/\nnode_modules/.vite/\n",
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"devDependencies":{"webpack":"^5","vite":"^5"}}"#,
    )
    .unwrap();
    let webpack_cache = root.join("node_modules/.cache/webpack");
    fs::create_dir_all(&webpack_cache).unwrap();
    fs::write(webpack_cache.join("pack"), "cache").unwrap();
    let vite_deps = root.join("node_modules/.vite/deps");
    fs::create_dir_all(&vite_deps).unwrap();
    fs::write(vite_deps.join("_metadata.json"), "{}").unwrap();
    fs::write(root.join("node_modules/.vite/neighbor.txt"), "preserve").unwrap();

    let plan = preview(root, 0, 0, None).unwrap();
    assert!(directories(&plan).any(|path| path == Path::new("node_modules/.cache/webpack")));
    assert!(directories(&plan).any(|path| path == Path::new("node_modules/.vite/deps")));
    plan.delete().unwrap();
    assert!(!webpack_cache.exists());
    assert!(!vite_deps.exists());
    assert!(root.join("node_modules/.vite/neighbor.txt").is_file());
    assert!(root.join("node_modules").exists());
}

fn object_fixture(root: &Path) -> std::path::PathBuf {
    fs::write(root.join("Makefile"), "all:\n").unwrap();
    fs::write(root.join("unit.c"), "int unit;\n").unwrap();
    let object = root.join("unit.o");
    let mut header = [0; 20];
    header[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    header[16..18].copy_from_slice(&1u16.to_le_bytes()); // ET_REL
    fs::write(&object, [header.as_slice(), b"payload"].concat()).unwrap();
    object
}

#[test]
fn generated_object_is_deleted_but_arbitrary_object_is_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let object = object_fixture(root);
    fs::write(root.join("unrelated.obj"), b"MZnot-object").unwrap();
    let plan = preview(root, 0, 0, None).unwrap();
    assert_eq!(file_count(&plan), 1);
    plan.delete().unwrap();
    assert!(!object.exists());
    assert!(root.join("unrelated.obj").exists());
}

#[test]
fn validated_build_files_are_individual_candidates_and_revalidated_on_clean() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("build.ninja"), "rule cc\n").unwrap();
    fs::write(root.join(".ninja_log"), "# ninja log v7\n").unwrap();
    let mut deps = b"# ninjadeps\n".to_vec();
    deps.extend_from_slice(&4_u32.to_le_bytes());
    deps.extend_from_slice(&[0; 4]);
    fs::write(root.join(".ninja_deps"), deps).unwrap();
    fs::write(root.join(".ninja_log.backup"), "# ninja log v7\n").unwrap();

    let plan = preview(root, 0, 0, None).unwrap();
    assert_eq!(file_count(&plan), 2);
    fs::write(root.join(".ninja_log"), "not a ninja log").unwrap(); // same length
    assert!(plan.delete().is_err());
    assert!(root.join(".ninja_log").exists());
    assert!(!root.join(".ninja_deps").exists());
    fs::write(root.join(".ninja_log"), "# ninja log v7\n").unwrap();
    preview(root, 0, 0, None).unwrap().delete().unwrap();
    assert!(!root.join(".ninja_log").exists());
    assert!(root.join("build.ninja").exists());
    assert!(root.join(".ninja_log.backup").exists());
}

#[test]
fn out_of_source_object_requires_a_literal_scoped_make_rule() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path();
    let objects = project.join("obj");
    fs::create_dir(&objects).unwrap();
    fs::create_dir(project.join("src")).unwrap();
    let object = objects.join("unit.obj");
    fs::write(&object, coff_header()).unwrap();
    fs::write(project.join("src/unit.cpp"), "").unwrap();
    let makefile = project.join("Makefile");
    fs::write(
        &makefile,
        "# obj/unit.obj: src/unit.cpp\nobj/unit.obj: $(SOURCE)\n",
    )
    .unwrap();
    assert!(!crate::rules::native::object::generated_object(
        &object, project
    ));
    fs::write(&makefile, "obj/unit.obj: src/unit.cpp\n").unwrap();
    assert!(!crate::rules::native::object::generated_object(
        &object, &objects
    ));
    preview(project, 0, 0, None).unwrap().delete().unwrap();
    assert!(!object.exists());
    assert!(project.join("src/unit.cpp").is_file());
}

#[test]
fn source_or_build_evidence_is_required() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("unit.c"), "int unit;\n").unwrap();
    fs::write(root.join("unit.o"), b"\x7fELF\x02\x01\x01\x00obj").unwrap();
    assert!(!crate::rules::native::object::generated_object(
        &root.join("unit.o"),
        root
    ));
    fs::write(root.join("Makefile"), "").unwrap();
    fs::remove_file(root.join("unit.c")).unwrap();
    assert!(!crate::rules::native::object::generated_object(
        &root.join("unit.o"),
        root
    ));
}

#[test]
fn executable_renamed_to_object_is_not_deleted_and_dotted_stem_matches() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("Makefile"), "").unwrap();
    fs::write(root.join("program.c"), "").unwrap();
    let mut header = [0; 20];
    header[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    header[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
    let executable = root.join("program.o");
    fs::write(&executable, header).unwrap();
    fs::write(root.join("unit.test.cpp"), "").unwrap();
    let dotted = root.join("unit.test.obj");
    let coff = coff_header();
    fs::write(&dotted, coff).unwrap();

    assert!(!crate::rules::native::object::generated_object(
        &executable,
        root
    ));
    assert!(crate::rules::native::object::generated_object(
        &dotted, root
    ));
    let plan = preview(root, 0, 0, None).unwrap();
    assert_eq!(file_count(&plan), 1);
    plan.delete().unwrap();
    assert!(executable.exists());
    assert!(!dotted.exists());
}

fn coff_header() -> [u8; 20] {
    let mut header = [0; 20];
    header[..2].copy_from_slice(&0x8664u16.to_le_bytes());
    header[2..4].copy_from_slice(&1u16.to_le_bytes());
    header
}

#[test]
fn object_evidence_is_revalidated_before_unlink() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let object = object_fixture(root);
    let plan = preview(root, 0, 0, None).unwrap();
    fs::remove_file(root.join("unit.c")).unwrap();
    assert!(plan.delete().is_err());
    assert!(object.exists());
}

#[test]
fn moved_typescript_cache_setting_invalidates_an_existing_plan() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path();
    let config = project.join("tsconfig.json");
    let info = project.join("cache/app.tsbuildinfo");
    fs::create_dir(project.join("cache")).unwrap();
    fs::write(project.join("demo.ts"), "export const answer = 42;").unwrap();
    fs::write(
        &config,
        r#"{"compilerOptions":{"incremental":true,"tsBuildInfoFile":"cache/app.tsbuildinfo"}}"#,
    )
    .unwrap();
    let metadata = serde_json::json!({
        "version": "5.9.3", "root": [1], "fileNames": ["../demo.ts"],
        "fileInfos": ["8ddd56a4478052aac936a9d31d6ef165ee3968c394156d6eb2856438c23cb8f1"],
        "options": {"tsBuildInfoFile": "./app.tsbuildinfo"}
    });
    fs::write(&info, metadata.to_string()).unwrap();

    let plan = preview(project, 50, 0, None).unwrap();
    assert_eq!(file_count(&plan), 1);
    fs::write(&config, r#"{"compilerOptions":{"incremental":true}}"#).unwrap();
    assert!(plan.delete().is_err());
    assert!(info.is_file());
}

#[test]
fn marker_created_after_discovery_blocks_removal_even_if_size_is_unchanged() {
    for location in [
        ".buildshedkeep",
        "app/.buildshedkeep",
        "app/target/nested/.buildshedkeep",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let plan = plan_ignored_targets(root, &["app"]);
        let marker = root.join(location);
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(marker, "").unwrap();
        let error = plan.delete().unwrap_err().to_string();
        assert!(error.contains("keep marker"), "{error}");
        assert!(root.join("app/target/.rustc_info.json").exists());
    }
}

#[test]
fn git_index_changes_after_discovery_protect_planned_outputs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let plan = plan_ignored_targets(root, &["a", "b"]);
    git(root, &["add", "-f", "b/target/.rustc_info.json"]);
    assert!(plan.delete().is_err());
    assert!(!root.join("a/target").exists());
    assert!(root.join("b/target/.rustc_info.json").is_file());
}

#[test]
fn deletion_observes_new_ignore_exceptions_after_a_bulk_scan() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let plan = plan_ignored_targets(root, &["a", "b", "c", "d"]);
    fs::write(root.join(".gitignore"), "target/\n!c/target/\n").unwrap();
    assert!(plan.delete().is_err());
    assert!(!root.join("b/target").exists());
    assert!(root.join("c/target/.rustc_info.json").is_file());
    assert!(root.join("d/target/.rustc_info.json").is_file());
}

#[test]
fn withdrawn_project_marker_invalidates_a_plan_before_deletion() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    fs::write(root.join("target/.rustc_info.json"), "{}").unwrap();
    fs::write(root.join("build.ninja"), "rule cc\n").unwrap();
    fs::write(root.join(".ninja_log"), "# ninja log v7\n").unwrap();
    let plan = preview(root, 50, 0, None).unwrap();
    assert_eq!(file_count(&plan), 1);

    fs::remove_file(root.join("Cargo.toml")).unwrap();
    assert!(plan.delete().is_err());
    assert!(root.join("target/.rustc_info.json").exists());
    // The file was discovered first, but directories are applied before files.
    assert!(root.join(".ninja_log").exists());
}

#[cfg(unix)]
#[test]
fn replacement_with_identical_markers_and_size_is_not_deleted() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let target = root.join("target");
    fs::create_dir(&target).unwrap();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    fs::write(target.join(".rustc_info.json"), "{}").unwrap();
    let plan = preview(root, 50, 0, None).unwrap();

    fs::rename(&target, root.join("old-target")).unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(target.join(".rustc_info.json"), "{}").unwrap();
    assert!(plan.delete().is_err());
    assert!(target.join(".rustc_info.json").exists());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn marker_added_after_compression_discovery_preserves_source() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = root.join("large.bin");
    fs::write(&source, vec![b'x'; 1024 * 1024]).unwrap();
    let plan = preview(root, 0, 0, Some(3)).unwrap();
    assert_eq!(plan.compressions.len(), 1);
    fs::write(root.join(crate::protection::KEEP_MARKER), "").unwrap();
    assert!(plan.delete().is_err());
    assert!(source.is_file());
    assert!(!crate::compression::destination(&source).exists());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn bundle_evidence_added_after_compression_discovery_preserves_source() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let resources = root.join("Foo.app/Contents/Resources");
    fs::create_dir_all(&resources).unwrap();
    let source = resources.join("app.asar");
    fs::write(&source, vec![b'x'; 1024 * 1024]).unwrap();
    let plan = preview(root, 0, 0, Some(3)).unwrap();
    assert_eq!(plan.compressions.len(), 1);
    fs::write(root.join("Foo.app/Contents/Info.plist"), "").unwrap();
    let error = plan.delete().unwrap_err().to_string();
    assert!(error.contains("Foo.app"), "{error}");
    assert!(source.is_file());
    assert!(!crate::compression::destination(&source).exists());
}

#[cfg(unix)]
#[test]
fn an_entry_unreadable_after_discovery_blocks_removal() {
    use std::os::unix::fs::PermissionsExt;
    // Permission checks do not apply to root, as in the Linux test container.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    let release = root.join("target/release");
    fs::create_dir_all(&release).unwrap();
    fs::write(root.join("target/.rustc_info.json"), "{}").unwrap();
    fs::write(release.join("app"), "x").unwrap();
    let plan = preview(root, 1, 0, None).unwrap();
    assert_eq!(
        directories(&plan).collect::<Vec<_>>(),
        [Path::new("target")]
    );
    fs::set_permissions(&release, fs::Permissions::from_mode(0o000)).unwrap();
    let result = plan.delete();
    fs::set_permissions(&release, fs::Permissions::from_mode(0o755)).unwrap();
    let error = result.unwrap_err().to_string();
    assert!(error.contains("unreadable"), "{error}");
    assert!(release.join("app").is_file());
}

#[test]
fn a_failed_check_keeps_its_candidate_and_every_later_one() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    // More than one batch, with two failures inside the first.
    let projects: Vec<String> = (0..20).map(|index| format!("p{index:02}")).collect();
    let names: Vec<&str> = projects.iter().map(String::as_str).collect();
    let plan = plan_ignored_targets(root, &names);
    for changed in ["p07", "p11"] {
        fs::write(root.join(changed).join("target/added"), [1]).unwrap();
    }
    let error = plan.delete().unwrap_err().to_string();
    assert!(error.contains("p07"), "{error}");
    assert!(error.ends_with("7 prior candidates deleted"), "{error}");
    for (index, name) in names.iter().enumerate() {
        assert_eq!(
            root.join(name).join("target").exists(),
            index >= 7,
            "{name}"
        );
    }
}

#[test]
fn an_output_stays_when_an_earlier_deletion_took_its_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    // Maven builds the pages that Next.js would need to build `.next` again.
    for dir in ["pages/maven-status", ".next/server"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    for (file, text) in [
        (
            "pom.xml",
            "<project><build><directory>pages</directory></build></project>",
        ),
        ("package.json", r#"{"dependencies":{"next":"1"}}"#),
        ("pages/index.js", ""),
        (".next/BUILD_ID", ""),
        (".next/routes-manifest.json", ""),
        (".next/required-server-files.json", ""),
    ] {
        fs::write(root.join(file), text).unwrap();
    }
    let mut plan = preview(root, 50, 0, None).unwrap();
    plan.candidates.reverse(); // `--reclaim` deletes the largest first.
    assert_eq!(
        directories(&plan).collect::<Vec<_>>(),
        [Path::new("pages"), Path::new(".next")]
    );
    let error = plan.delete().unwrap_err().to_string();
    assert!(error.contains(".next"), "{error}");
    assert!(!root.join("pages").exists() && root.join(".next/BUILD_ID").exists());
}

#[test]
fn a_worktree_that_changed_after_planning_keeps_its_outputs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let owner = root.join("owner");
    let checkout = root.join("topic");
    fs::create_dir(&owner).unwrap();
    target_and_object(&owner);
    fs::remove_dir_all(owner.join("target")).unwrap();
    git(&owner, &["add", ".gitignore", "Cargo.toml"]);
    let identity = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
    let commit = ["-c", "commit.gpgsign=false", "commit", "-qm", "initial"];
    git(&owner, &[identity.as_slice(), &commit].concat());
    let path = checkout.to_str().unwrap();
    git(&owner, &["worktree", "add", "-qb", "topic", path]);
    let output = checkout.join("target");
    fs::create_dir(&output).unwrap();
    fs::write(output.join(".rustc_info.json"), "{}").unwrap();

    let admin = owner.join(".git/worktrees/topic");
    let hidden = owner.join(".git/topic");
    let plan = || {
        let plan = preview(root, 50, 0, None).unwrap();
        assert_eq!(directories(&plan).count(), 1);
        plan
    };
    let locked = plan();
    git(&owner, &["worktree", "lock", path]);
    assert!(locked.delete().is_err());
    git(&owner, &["worktree", "unlock", path]);

    let unregistered = plan();
    fs::rename(&admin, &hidden).unwrap();
    assert!(unregistered.delete().is_err());
    fs::rename(&hidden, &admin).unwrap();

    // Registered again, but not as the worktree that was planned.
    let replaced = plan();
    fs::rename(&admin, &hidden).unwrap();
    fs::create_dir(&admin).unwrap();
    for entry in fs::read_dir(&hidden).unwrap() {
        let entry = entry.unwrap().path();
        fs::rename(&entry, admin.join(entry.file_name().unwrap())).unwrap();
    }
    assert!(replaced.delete().is_err());

    let kept = plan();
    fs::write(owner.join(".buildshedkeep"), "").unwrap();
    assert!(kept.delete().is_err());
    fs::remove_file(owner.join(".buildshedkeep")).unwrap();

    // Without its `.git` the worktree looks like a plain directory.
    let detached = plan();
    fs::rename(checkout.join(".git"), root.join("pointer")).unwrap();
    assert!(detached.delete().is_err());
    fs::rename(root.join("pointer"), checkout.join(".git")).unwrap();

    // The route to the owner now leads through the worktree itself.
    let moved = plan();
    let inside = checkout.join("owner");
    fs::rename(&owner, &inside).unwrap();
    git(&inside, &["worktree", "repair", path]);
    assert!(moved.delete().is_err());
    fs::rename(&inside, &owner).unwrap();
    git(&owner, &["worktree", "repair", path]);
    assert!(output.exists());
    plan().delete().unwrap();
    assert!(!output.exists() && checkout.join("Cargo.toml").exists());
}
