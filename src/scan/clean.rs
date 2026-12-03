//! Revalidate and apply candidates collected by [`super::scan`].

use super::{Candidate, Plan, display_path};
use crate::protection::Protection;
use crate::{
    Result, compression,
    tree::{self, Identity},
    vcs::VerifiedWorktrees,
};
use std::{
    collections::HashSet,
    path::{Component, PathBuf},
};

impl Plan {
    /// Keep only exact preview paths. All requests must match before the plan can be applied.
    pub(super) fn select(mut self, paths: &[PathBuf]) -> Result<Self> {
        let mut unmatched = HashSet::with_capacity(paths.len());
        for path in paths {
            if path.as_os_str().is_empty()
                || path.components().any(|part| part == Component::ParentDir)
            {
                return Err(format!("invalid candidate path: {path:?}").into());
            }
            // Path equality normalizes some spellings; match native units instead.
            unmatched.insert(path.as_os_str());
        }
        self.worktrees
            .retain(|item| unmatched.remove(display_path(&self.root, item.path()).as_os_str()));
        self.items
            .retain(|item| unmatched.remove(item.path.as_path().as_os_str()));
        self.files
            .retain(|item| unmatched.remove(item.path.as_path().as_os_str()));
        if let Some(path) = paths
            .iter()
            .find(|path| unmatched.contains(path.as_os_str()))
        {
            return Err(format!("not a verified removal candidate: {path:?}").into());
        }
        Ok(self)
    }

    /// Revalidate one candidate's route, protection status, and identity, then remove it.
    fn apply(&self, item: &Candidate) -> Result<()> {
        self.check_checkout_scope()?;
        let path = tree::validate_route(&self.root, &item.path, |ancestor| {
            self.blocks_descendants(ancestor)
        })?;
        if crate::worktrees::opaque_checkout(&path)? {
            return Err(format!("candidate is a Git checkout: {path:?}").into());
        }
        if tree::kept_by_ancestor(&path)? {
            return Err(format!("refusing to remove {path:?}: {}", Protection::KeepMarker).into());
        }
        if Identity::from_metadata(&path.symlink_metadata()?) != item.identity {
            return Err(format!("candidate directory changed: {path:?}").into());
        }
        item.removal.apply(&self.root, &path)
    }

    /// Recheck the file route, metadata stamp, and both Git names at each commit point.
    fn compress(&self, item: &super::CompressionCandidate) -> Result<Option<u64>> {
        let path = self.root.join(item.path.as_path());
        let validate = || -> Result<()> {
            self.check_checkout_scope()?;
            tree::validate_file_route(&self.root, &item.path, |ancestor| {
                self.blocks_descendants(ancestor)
            })?;
            let parent = path.parent().ok_or("missing compression parent")?;
            if tree::kept_by_ancestor(parent)? {
                return Err(
                    format!("refusing to compress {path:?}: {}", Protection::KeepMarker).into(),
                );
            }
            let mut verified = VerifiedWorktrees::default();
            if verified.protection(parent, &path)?.is_some() {
                return Err(format!("compression candidate is protected: {path:?}").into());
            }
            let dest = compression::destination(&path);
            if verified.protection(parent, &dest)?.is_some() {
                return Err(format!("compression destination is protected: {dest:?}").into());
            }
            if compression::eligible::Stamp::read(&path)?.as_ref() != Some(&item.stamp) {
                return Err(format!("compression candidate changed: {path:?}").into());
            }
            Ok(())
        };
        compression::archive(&path, item.level, &item.stamp, validate)
            .map_err(|error| format!("compressing {path:?}: {error}").into())
    }

    /// Consume this scan's candidates, revalidating each immediately before removal.
    ///
    /// # Errors
    /// Stops at the first failed check or deletion. Earlier deletions stand;
    /// a failed directory removal may itself be partial.
    pub(crate) fn delete(self) -> Result<()> {
        let mut bytes = 0_u128;
        let mut deleted = 0;
        for item in &self.worktrees {
            let path = display_path(&self.root, item.path());
            self.remove_worktree(item).map_err(|err| {
                format!("stopped at {path:?}: {err}; {deleted} prior candidates deleted")
            })?;
            bytes += u128::from(item.bytes);
            deleted += 1;
            println!("DELETED   {:>12} B  {path:?}", item.bytes);
        }
        for item in &self.items {
            self.apply(item).map_err(|err| {
                format!(
                    "stopped at {:?}: {err}; {deleted} prior candidates deleted",
                    item.path
                )
            })?;
            bytes += u128::from(item.removal.bytes);
            deleted += 1;
            println!("DELETED   {:>12} B  {:?}", item.removal.bytes, item.path);
        }
        for item in &self.files {
            self.remove_file(item).map_err(|err| {
                format!(
                    "stopped at {:?}: {err}; {deleted} prior candidates deleted",
                    item.path
                )
            })?;
            bytes += u128::from(item.bytes);
            deleted += 1;
            println!(
                "DELETED   {:>12} B  {:?}  [{}]",
                item.bytes,
                item.path,
                item.hint.label()
            );
        }
        let mut compressed = 0usize;
        let mut reduced = 0_u128;
        for item in &self.compressions {
            if let Some(archive_bytes) = self.compress(item)? {
                compressed += 1;
                let saved = item.stamp.bytes.saturating_sub(archive_bytes);
                reduced += u128::from(saved);
                println!("COMPRESSED {:>12} B saved  {:?}", saved, item.path);
            } else {
                println!("NOT COMPRESSED             {:?}", item.path);
            }
        }
        println!("Deleted {deleted} outputs ({bytes} logical bytes).");
        if self.compress_level.is_some() {
            println!("Compressed {compressed} files ({reduced} logical bytes saved).");
        }
        Ok(())
    }

    fn remove_file(&self, item: &super::FileCandidate) -> Result<()> {
        self.check_checkout_scope()?;
        let path = tree::validate_file_route(&self.root, &item.path, |ancestor| {
            self.blocks_descendants(ancestor)
        })?;
        let parent = path.parent().ok_or("missing generated file parent")?;
        if tree::kept_by_ancestor(parent)? {
            return Err(format!("refusing to remove {path:?}: {}", Protection::KeepMarker).into());
        }
        let metadata = path.symlink_metadata()?;
        if !metadata.file_type().is_file()
            || Identity::from_metadata(&metadata) != item.identity
            || metadata.len() != item.bytes
            || super::build_files::recognize(&path, &self.root) != Some(item.hint)
        {
            return Err(format!("generated file candidate changed: {path:?}").into());
        }
        if VerifiedWorktrees::default()
            .protection(parent, &path)?
            .is_some()
        {
            return Err(format!("generated file candidate is protected: {path:?}").into());
        }
        std::fs::remove_file(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::scan;
    use std::{fs, path::Path};

    const TEXT: scan::Output<'static> = scan::Output::Full { json: false };

    fn git(root: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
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
        let plan = scan::scan(&owner, 50, 0, TEXT, None).unwrap();
        assert_eq!(plan.worktrees.len(), 1);
        fs::File::open(checkout.join(".git"))
            .unwrap()
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
            .unwrap();
        assert!(plan.delete().is_err());
        assert!(checkout.join("tracked").exists());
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
        let plan = scan::scan(root, 50, 30, TEXT, None).unwrap();
        assert_eq!(plan.items.len(), projects.len());
        plan
    }

    #[test]
    fn configured_cargo_target_is_scanned_and_cleaned_but_unmarked_near_miss_survives() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        git(root, &["init", "-q"]);
        fs::write(root.join(".gitignore"), "artifacts/\n").unwrap();
        fs::create_dir_all(root.join(".cargo")).unwrap();
        fs::write(
            root.join(".cargo/config.toml"),
            "[build]\ntarget-dir = \"artifacts\"\n",
        )
        .unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname='fixture'\nversion='0.1.0'\n",
        )
        .unwrap();
        let output = root.join("artifacts");
        fs::create_dir_all(&output).unwrap();
        fs::write(output.join(".rustc_info.json"), "{}").unwrap();
        let unrelated = root.join("other");
        fs::create_dir_all(&unrelated).unwrap();
        fs::write(unrelated.join("keep.txt"), "not output").unwrap();

        let plan = scan::scan(root, 50, 30, TEXT, None).unwrap();
        assert_eq!(plan.items.len(), 1);
        plan.delete().unwrap();
        assert!(!output.exists());
        assert!(unrelated.join("keep.txt").exists());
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

        let plan = scan::scan(root, 0, 30, TEXT, None).unwrap();
        assert!(
            plan.items
                .iter()
                .any(|item| item.path.as_path() == Path::new("node_modules/.cache/webpack"))
        );
        assert!(
            plan.items
                .iter()
                .any(|item| item.path.as_path() == Path::new("node_modules/.vite/deps"))
        );
        plan.delete().unwrap();
        assert!(!webpack_cache.exists());
        assert!(!vite_deps.exists());
        assert!(root.join("node_modules/.vite/neighbor.txt").is_file());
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
        let plan = scan::scan(root, 0, 30, TEXT, None).unwrap();
        assert_eq!(plan.files.len(), 1);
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

        let plan = scan::scan(root, 0, 30, TEXT, None).unwrap();
        assert_eq!(plan.files.len(), 2);
        fs::write(root.join(".ninja_log"), "replaced").unwrap();
        assert!(plan.delete().is_err());
        assert!(root.join(".ninja_log").exists());
        assert!(!root.join(".ninja_deps").exists());
        assert!(root.join(".ninja_log.backup").exists());
    }

    #[test]
    fn clean_removes_only_validated_build_cache_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("build.ninja"), "rule cc\n").unwrap();
        fs::write(root.join(".ninja_log"), "# ninja log v7\n").unwrap();
        let mut deps = b"# ninjadeps\n".to_vec();
        deps.extend_from_slice(&4_u32.to_le_bytes());
        deps.extend_from_slice(&[0; 4]);
        fs::write(root.join(".ninja_deps"), deps).unwrap();
        fs::write(root.join(".ninja_log.backup"), "keep").unwrap();

        let plan = scan::scan(root, 0, 30, TEXT, None).unwrap();
        assert_eq!(plan.files.len(), 2);
        plan.delete().unwrap();
        assert!(!root.join(".ninja_log").exists());
        assert!(!root.join(".ninja_deps").exists());
        assert!(root.join("build.ninja").exists());
        assert!(root.join(".ninja_log.backup").exists());
    }

    #[test]
    fn git_ignored_and_untracked_generated_objects_are_candidates() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        git(root, &["init", "-q"]);
        fs::write(root.join(".gitignore"), "*.o\n").unwrap();
        let object = object_fixture(root);
        let plan = scan::scan(root, 0, 30, TEXT, None).unwrap();
        assert_eq!(plan.files.len(), 1);
        plan.delete().unwrap();
        assert!(!object.exists());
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
        assert!(!crate::scan::files::generated_object(&object, project));
        fs::write(&makefile, "obj/unit.obj: src/unit.cpp\n").unwrap();
        assert!(!crate::scan::files::generated_object(&object, &objects));
        scan::scan(project, 0, 30, TEXT, None)
            .unwrap()
            .delete()
            .unwrap();
        assert!(!object.exists());
        assert!(project.join("src/unit.cpp").is_file());
    }

    #[test]
    fn source_or_build_evidence_is_required() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("unit.c"), "int unit;\n").unwrap();
        fs::write(root.join("unit.o"), b"\x7fELF\x02\x01\x01\x00obj").unwrap();
        assert!(!crate::scan::files::generated_object(
            &root.join("unit.o"),
            root
        ));
        fs::write(root.join("Makefile"), "").unwrap();
        fs::remove_file(root.join("unit.c")).unwrap();
        assert!(!crate::scan::files::generated_object(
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

        assert!(!crate::scan::files::generated_object(&executable, root));
        assert!(crate::scan::files::generated_object(&dotted, root));
        let plan = scan::scan(root, 0, 30, TEXT, None).unwrap();
        assert_eq!(plan.files.len(), 1);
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
        let plan = scan::scan(root, 0, 30, TEXT, None).unwrap();
        fs::remove_file(root.join("unit.c")).unwrap();
        assert!(plan.delete().is_err());
        assert!(object.exists());
    }

    #[test]
    fn marker_created_after_discovery_blocks_removal_even_if_size_is_unchanged() {
        for location in [
            ".purgokeep",
            "app/.purgokeep",
            "app/target/nested/.purgokeep",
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
        let plan = scan::scan(root, 50, 30, TEXT, None).unwrap();

        fs::remove_file(root.join("Cargo.toml")).unwrap();
        assert!(plan.delete().is_err());
        assert!(root.join("target/.rustc_info.json").exists());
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
        let plan = scan::scan(root, 50, 30, TEXT, None).unwrap();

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
        let plan = scan::scan(root, 0, 30, TEXT, Some(3)).unwrap();
        assert_eq!(plan.compressions.len(), 1);
        fs::write(root.join(crate::tree::KEEP_MARKER), "").unwrap();
        assert!(plan.delete().is_err());
        assert!(source.is_file());
        assert!(!crate::compression::destination(&source).exists());
    }
}
