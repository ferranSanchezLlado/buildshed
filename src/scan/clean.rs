//! Revalidate and apply candidates collected by [`super::scan`].

use super::{Candidate, Plan};
use crate::protection::Protection;
use crate::{
    Result, removal,
    tree::{self, Identity},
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

    /// Consume this scan's candidates, revalidating each immediately before removal.
    ///
    /// # Errors
    /// Stops at the first failed check or deletion. Earlier deletions stand;
    /// a failed directory removal may itself be partial.
    pub(crate) fn delete(self) -> Result<()> {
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
        println!(
            "Deleted {} outputs ({bytes} logical bytes).",
            self.items.len()
        );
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
        let plan = scan::scan(root, 50, false, false).unwrap();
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
        let plan = scan::scan(root, 50, false, false).unwrap();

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
        let plan = scan::scan(root, 50, false, false).unwrap();

        fs::rename(&target, root.join("old-target")).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(target.join(".rustc_info.json"), "{}").unwrap();
        assert!(plan.delete().is_err());
        assert!(target.join(".rustc_info.json").exists());
    }
}
