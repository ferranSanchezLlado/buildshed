//! The candidates a scan found, and exact selection of preview paths.

use super::{display_path, removal::Removal, report::Size, scope::Scope};
use crate::{
    Result,
    compression::eligible::Stamp,
    fs::{Identity, RelativePath},
    protection::Protection,
    rules,
    vcs::{loose::Loose, worktrees::Measured},
};
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
};

/// A scan's scope and the eligible candidates discovered beneath it.
pub(crate) struct Plan {
    pub(super) scope: Scope,
    pub(super) candidates: Vec<Candidate>,
    pub(super) compressions: Vec<CompressionCandidate>,
    /// The Git directories, relative to the root, whose loose objects `clean` packs.
    pub(super) packs: Vec<(PathBuf, Loose)>,
    /// Linked worktrees that stay, each with its owner, as recorded in the log.
    pub(super) kept: Vec<(PathBuf, PathBuf)>,
    /// `--compress` was given, so summaries report compression counts.
    pub(super) compression_enabled: bool,
    /// Report changes as JSON Lines, like the preview.
    pub(super) json: bool,
}

/// Something `clean` deletes.
pub(super) enum Candidate {
    Worktree(Measured),
    Directory(DirectoryCandidate),
    File(FileCandidate),
}

pub(super) struct DirectoryCandidate {
    pub(super) path: RelativePath,
    pub(super) removal: Removal,
    /// Detects a directory replaced after discovery.
    pub(super) identity: Identity,
}

pub(super) struct FileCandidate {
    pub(super) path: RelativePath,
    pub(super) bytes: u64,
    pub(super) identity: Identity,
    pub(super) hint: rules::file::Hint,
}

pub(super) struct CompressionCandidate {
    pub(super) path: RelativePath,
    pub(super) stamp: Stamp,
    pub(super) level: u8,
    /// The worktree whose `info/exclude` must name the archive for Git to ignore it.
    pub(super) exclude: Option<PathBuf>,
}

impl Candidate {
    /// The path shown in previews: relative to `root`, or absolute for an
    /// external worktree.
    pub(super) fn path<'a>(&'a self, root: &Path) -> &'a Path {
        match self {
            Self::Worktree(item) => display_path(root, item.path()),
            Self::Directory(item) => item.path.as_path(),
            Self::File(item) => item.path.as_path(),
        }
    }

    pub(super) fn bytes(&self) -> u64 {
        match self {
            Self::Worktree(item) => item.bytes,
            Self::Directory(item) => item.removal.bytes,
            Self::File(item) => item.bytes,
        }
    }

    /// Selection and cleanup handle worktrees, then directories, then files.
    fn apply_order(&self) -> u8 {
        match self {
            Self::Worktree(_) => 0,
            Self::Directory(item) if item.removal.first() => 1,
            Self::Directory(_) => 2,
            Self::File(_) => 3,
        }
    }
}

impl Plan {
    /// Whether the plan changes nothing.
    pub(crate) fn is_empty(&self) -> bool {
        self.leaves_files() && self.packs.is_empty()
    }

    /// Whether the plan neither deletes nor compresses a file, so that there is
    /// nothing to restore.
    pub(super) fn leaves_files(&self) -> bool {
        self.candidates.is_empty() && self.compressions.is_empty()
    }

    /// Total logical bytes of the removal candidates.
    pub(super) fn bytes(&self) -> u128 {
        self.candidates
            .iter()
            .map(|item| u128::from(item.bytes()))
            .sum()
    }

    /// Total logical bytes of the files to compress.
    pub(super) fn compression_bytes(&self) -> u128 {
        let sizes = self.compressions.iter().map(|item| item.stamp.bytes);
        sizes.map(u128::from).sum()
    }

    /// Total disk space of the loose objects to pack.
    pub(super) fn pack_bytes(&self) -> u128 {
        let sizes = self.packs.iter().map(|(_, loose)| loose.bytes);
        sizes.map(u128::from).sum()
    }

    /// Sort into apply order, keeping discovery order within each kind.
    pub(super) fn order_candidates(&mut self) {
        self.candidates.sort_by_key(Candidate::apply_order);
    }

    /// Taking the largest first minimizes the number of removals. For the
    /// last slot, take the smallest output that still covers the remaining
    /// bytes. Break size ties by preview path, independent of discovery order.
    pub(super) fn reclaim(&mut self, goal: u64) -> Result<()> {
        let root = &self.scope.root;
        let items = &mut self.candidates;
        items.sort_unstable_by(|a, b| {
            b.bytes()
                .cmp(&a.bytes())
                .then_with(|| a.path(root).as_os_str().cmp(b.path(root).as_os_str()))
        });
        let mut remaining = goal;
        for i in 0..items.len() {
            if items[i].bytes() < remaining {
                remaining -= items[i].bytes();
                continue;
            }
            let last = (i..items.len())
                .take_while(|&j| items[j].bytes() >= remaining)
                .min_by_key(|&j| items[j].bytes())
                .expect("the current output covers the remaining bytes");
            items.swap(i, last);
            items.truncate(i + 1);
            self.order_candidates();
            return Ok(());
        }
        Err(format!(
            "cannot reclaim {}: only {} eligible ({} bytes short); nothing changed",
            Size(goal.into()),
            Size((goal - remaining).into()),
            remaining
        )
        .into())
    }

    /// Keep only exact preview paths. Every requested path must match, or nothing is kept.
    ///
    /// `given_root` is the root as spelled on the command line, made absolute
    /// without resolving links; an absolute path may start with it or with the
    /// canonical root.
    pub(super) fn select(
        mut self,
        paths: &[PathBuf],
        given_root: Option<&Path>,
        protected: &[(PathBuf, Protection)],
    ) -> Result<Self> {
        let roots = [Some(self.scope.root.as_path()), given_root];
        let spelled = paths
            .iter()
            .map(|path| {
                preview_spelling(path, roots.iter().flatten().copied())
                    .ok_or_else(|| format!("invalid candidate path: {path:?}"))
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        // Path equality normalizes some spellings; match native units instead.
        let mut unmatched: HashSet<_> = spelled.iter().map(|path| path.as_os_str()).collect();
        self.order_candidates();
        self.candidates
            .retain(|item| unmatched.remove(item.path(&self.scope.root).as_os_str()));
        if let Some((path, spelled)) = paths
            .iter()
            .zip(&spelled)
            .find(|(_, spelled)| unmatched.contains(spelled.as_os_str()))
        {
            if let Some((_, reason)) = protected.iter().find(|(path, _)| path == spelled) {
                return Err(format!("{path:?} stays: {reason}").into());
            }
            return Err(format!(
                "not a candidate in this preview: {path:?}; use a path as \
                 `buildshed DIR -v` prints it (relative to DIR, or absolute beneath it)"
            )
            .into());
        }
        Ok(self)
    }
}

/// Spell a `--candidate` path the way the preview prints it, lexically and
/// never through the filesystem: strip a scan root from an absolute path, and
/// drop `.` components and repeated or trailing separators. A path with `..`
/// is invalid (`None`) rather than resolved. An absolute path outside every
/// root keeps its absolute spelling, which external worktrees use.
fn preview_spelling<'a>(path: &Path, roots: impl IntoIterator<Item = &'a Path>) -> Option<PathBuf> {
    if path.components().any(|part| part == Component::ParentDir) {
        return None;
    }
    let normalized: PathBuf = path
        .components()
        .filter(|part| *part != Component::CurDir)
        .collect();
    if !path.is_absolute() {
        return (!normalized.as_os_str().is_empty()).then_some(normalized);
    }
    match roots
        .into_iter()
        .find_map(|root| normalized.strip_prefix(root).ok())
    {
        Some(relative) if relative.as_os_str().is_empty() => None,
        Some(relative) => Some(relative.to_owned()),
        None => Some(normalized),
    }
}

#[cfg(test)]
mod tests {
    use super::preview_spelling;
    use std::path::{MAIN_SEPARATOR_STR as SEP, Path, PathBuf};

    #[test]
    fn candidate_spellings_normalize_lexically_to_the_preview_form() {
        let root = std::env::temp_dir().join("root");
        let expected = Path::new("api").join("target");
        let spell = |path: &str| preview_spelling(Path::new(path), [root.as_path()]);
        for path in [
            "api/target".to_owned(),
            "./api/target".to_owned(),
            "api/target/".to_owned(),
            format!("api{SEP}{SEP}target{SEP}"),
            format!(".{SEP}api{SEP}.{SEP}target"),
            root.join("api").join("target").display().to_string(),
            format!("{}{SEP}{SEP}api{SEP}target{SEP}", root.display()),
        ] {
            assert_eq!(spell(&path), Some(expected.clone()), "{path}");
        }
        for path in ["", ".", "./", "api/../target", "../root/api/target"] {
            assert_eq!(spell(path), None, "{path}");
        }
        assert_eq!(spell(&root.display().to_string()), None);
        // Outside the root, an absolute path stays absolute for external worktrees.
        let outside = std::env::temp_dir().join("elsewhere").join("wt");
        assert_eq!(spell(&outside.display().to_string()), Some(outside.clone()));
        // Case is exact on purpose.
        assert_eq!(spell("API/target"), Some(PathBuf::from("API/target")));
    }
}
