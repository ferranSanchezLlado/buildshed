//! Revalidate and apply candidates collected by [`super::scan`].

use super::{Candidate, Plan};
use crate::protection::Protection;
use crate::{
    Result, compression, removal,
    tree::{self, Identity},
    vcs::VerifiedWorktrees,
};

impl Plan {
    /// Revalidate one candidate's route, protection status, and identity, then remove it.
    fn apply(&self, item: &Candidate) -> Result<()> {
        let path = tree::validate_route(&self.root, &item.path, |ancestor| {
            removal::blocks_descendants(&self.root, ancestor, self.worktrees)
        })?;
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
            tree::validate_file_route(&self.root, &item.path, |ancestor| {
                removal::blocks_descendants(&self.root, ancestor, self.worktrees)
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
        if !self.compressions.is_empty() {
            compression::preflight()?;
        }
        let mut bytes = 0_u128;
        for (index, item) in self.items.iter().enumerate() {
            self.apply(item).map_err(|err| {
                format!(
                    "stopped at {:?}: {err}; {index} prior candidates deleted",
                    item.path
                )
            })?;
            bytes += u128::from(item.removal.bytes);
            println!("DELETED   {:>12} B  {:?}", item.removal.bytes, item.path);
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
        println!(
            "Deleted {} outputs ({bytes} logical bytes).",
            self.items.len()
        );
        if self.compress_level.is_some() {
            println!("Compressed {compressed} files ({reduced} logical bytes saved).");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::scan;
    use std::{fs, path::Path};

    fn git(root: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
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
        let plan = scan::scan(root, 50, false, false, None).unwrap();
        assert_eq!(plan.items.len(), projects.len());
        plan
    }

    #[test]
    fn marker_created_after_discovery_blocks_removal_even_if_size_is_unchanged() {
        for location in [
            ".archive-clean-keep",
            "app/.archive-clean-keep",
            "app/target/nested/.archive-clean-keep",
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
        let plan = scan::scan(root, 50, false, false, None).unwrap();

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
        let plan = scan::scan(root, 50, false, false, None).unwrap();

        fs::rename(&target, root.join("old-target")).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(target.join(".rustc_info.json"), "{}").unwrap();
        assert!(plan.delete().is_err());
        assert!(target.join(".rustc_info.json").exists());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn marker_added_after_compression_discovery_preserves_source() {
        if std::process::Command::new("zstd")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let source = root.join("large.bin");
        fs::write(&source, vec![b'x'; 1024 * 1024]).unwrap();
        let plan = scan::scan(root, 0, false, false, Some(3)).unwrap();
        assert_eq!(plan.compressions.len(), 1);
        fs::write(root.join(crate::tree::KEEP_MARKER), "").unwrap();
        assert!(plan.delete().is_err());
        assert!(source.is_file());
        assert!(!crate::compression::destination(&source).exists());
    }
}
