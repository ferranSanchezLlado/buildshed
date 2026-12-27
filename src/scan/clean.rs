//! Apply a confirmed [`Plan`]. Discovery may be minutes old, so each
//! candidate is checked again immediately before it changes:
//!
//! ```text
//!  every candidate  checkout scope unchanged, no keep marker at or above it,
//!                   route from the root still free of links, boundaries,
//!                   Git metadata, and recognized outputs; a linked worktree
//!                   on it still registered to the same owner, and not locked
//!  worktree         still registered, clean, and inactive (Measured::remove)
//!  directory        not a checkout; inspected again as in discovery, with the
//!                   same identity, rule and size (Removal::revalidate)
//!  file             same identity, size, and rule; not recent; not protected
//!  compression      same stamp; neither name protected, before the archive gets
//!                   its name and again before the source goes
//! ```
//!
//! Only what Git says is shared, because starting Git is slow: a batch of outputs
//! asks about all its members at once. Batches stay small so that little time
//! passes before the last of them is deleted. A batch of files is compressed in
//! parallel first, and only then asks Git, then once more before the sources go.
//!
//! The first failure stops cleanup; earlier changes stand. Loose Git objects are packed
//! last, where a failure changes nothing and only gives a warning.

use super::{
    Plan, display_path,
    plan::{Candidate, CompressionCandidate, DirectoryCandidate, FileCandidate},
    removal,
    report::{Event, Reporter, Size, plural},
    scope::RouteTarget,
};
use crate::{
    Result, compression,
    fs::Identity,
    log::{self, Record},
    protection::{self, Protection},
    rules::{self, versions},
    vcs::{self, VerifiedWorktrees, loose::loose, worktrees::Measured},
};
use rayon::prelude::*;
use std::path::Path;

/// Most outputs that share one view of their repositories.
const BATCH: usize = 16;

/// A batch ends once it holds this many bytes, so that its view is no older
/// than the time it takes to delete about one large output.
const BATCH_BYTES: u64 = 64 << 20;

/// Compression asks Git only once a batch is packed, so larger batches cost no safety,
/// and they share Git and the syncs and keep every thread busy. The size bounds the
/// temporary space.
const PACK_BATCH: usize = 64;
const PACK_BATCH_BYTES: u64 = 256 << 20;

/// On APFS, four threads delete about twice as fast as one; twelve only use
/// more processor time.
const DELETE_THREADS: usize = 4;

/// A file and the size of its archive, or `None` if it stays.
type Compressed<'a> = (&'a CompressionCandidate, Option<u64>);

/// What an output was made with, and the name of its list of versions.
type Origin = (Option<String>, Option<String>);

/// The length of the next batch of items with these `sizes`: at most `items`, and
/// none after `limit` bytes are reached.
fn batch_len(sizes: impl ExactSizeIterator<Item = u64>, items: usize, limit: u64) -> usize {
    let count = sizes.len();
    let mut bytes = 0_u64;
    let full = sizes.take(items).position(|size| {
        bytes = bytes.saturating_add(size);
        bytes >= limit
    });
    full.map_or(count.min(items), |last| last + 1)
}

/// Remove `path` and give its directory back the time of its last change: this one is
/// not a use, and a linked worktree must not look recent because of it.
fn keep_modified(path: &Path, remove: impl FnOnce() -> Result<()>) -> Result<()> {
    let parent = path.parent().ok_or("missing parent")?;
    let modified = parent.metadata()?.modified()?;
    remove()?;
    // Windows does not open a directory like this, so there it stays changed.
    let _ = std::fs::File::open(parent).and_then(|dir| dir.set_modified(modified));
    Ok(())
}

impl Plan {
    /// What to ask before applying this plan: what it deletes, compresses and packs.
    pub(crate) fn question(&self) -> String {
        let outputs = plural(self.candidates.len(), "output", "outputs");
        let files = plural(self.compressions.len(), "file", "files");
        let repositories = plural(self.packs.len(), "repository", "repositories");
        let parts = [
            ("delete", outputs, self.bytes()),
            ("compress", files, self.compression_bytes()),
            ("pack", repositories, self.pack_bytes()),
        ];
        let parts = parts.iter().filter(|(_, what, _)| !what.starts_with("0 "));
        let parts = parts.map(|(verb, what, bytes)| format!("{verb} {what} ({})", Size(*bytes)));
        let mut question = parts.collect::<Vec<_>>().join(" and ");
        if let Some(first) = question.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        question + "?"
    }

    /// Save the versions installed in each environment that this plan deletes.
    fn save_versions(&self) -> Result<Vec<Origin>> {
        let root = &self.scope.root;
        let save = |item: &Candidate| {
            let Candidate::Directory(item) = item else {
                return Ok((None, None));
            };
            let path = item.path.as_path();
            let (made_with, list) = versions::origin(&root.join(path), item.removal.hint())
                .map_err(|error| format!("cannot list the versions in {path:?}: {error}"))?;
            let saved = list.map(|(kind, list)| log::save(root, path, kind, &list));
            Ok((made_with, saved.transpose()?))
        };
        self.candidates.iter().map(save).collect()
    }

    /// Everything this plan is about to change, for the log, and the worktrees that a
    /// move of the tree would disconnect.
    fn records<'a>(&'a self, origins: &'a [Origin]) -> impl Iterator<Item = Record<'a>> {
        let root = &self.scope.root;
        let deleted = move |(item, (made_with, saved)): (&'a Candidate, &'a Origin)| {
            let path = item.path(root).into();
            let hint = match item {
                Candidate::Directory(item) => item.removal.hint(),
                Candidate::File(item) => item.hint.label,
                Candidate::Worktree(item) => {
                    return Record::Worktree {
                        path,
                        owner: display_path(root, item.owner()).into(),
                        branch: item.branch().into(),
                        commit: item.commit().map(Into::into),
                    };
                }
            };
            Record::Deleted {
                path,
                hint: hint.into(),
                made_with: made_with.as_deref().map(Into::into),
                saved: saved.as_deref().map(Into::into),
            }
        };
        let compressed = |item: &'a CompressionCandidate| Record::Compressed {
            path: item.path.as_path().into(),
        };
        let deleted = self.candidates.iter().zip(origins).map(deleted);
        let kept = self
            .kept
            .iter()
            .map(|(path, owner)| Record::LinkedWorktree {
                path: path.as_path().into(),
                owner: owner.as_path().into(),
            });
        let compressed = self.compressions.iter().map(compressed);
        deleted.chain(compressed).chain(kept)
    }

    /// Save the installed versions and record the plan, then revalidate and
    /// apply the candidates batch by batch, then compress. Reports each change
    /// as text, or as JSON Lines ending with a summary.
    ///
    /// # Errors
    /// Stops at the first failed check or deletion. Earlier deletions stand;
    /// a failed directory removal may itself be partial.
    pub(crate) fn delete(mut self) -> Result<()> {
        self.order_candidates();
        if !self.leaves_files() {
            self.save_versions()
                .and_then(|origins| log::append(&self.scope.root, self.records(&origins)))
                .map_err(|error| format!("nothing changed: {error}"))?;
        }
        let mut report = Reporter::new(std::io::stdout().lock(), self.json, false);
        let deleters = rayon::ThreadPoolBuilder::new()
            .num_threads(DELETE_THREADS)
            .stack_size(crate::THREAD_STACK)
            .build()?;
        let mut deleted = 0;
        let mut bytes = 0_u128;
        let mut rest = self.candidates.as_slice();
        while !rest.is_empty() {
            let sizes = rest.iter().map(|item| match item {
                // Removing a worktree changes its repository.
                Candidate::Worktree(_) => u64::MAX,
                _ => item.bytes(),
            });
            let (batch, tail) = rest.split_at(batch_len(sizes, BATCH, BATCH_BYTES));
            rest = tail;
            let verified = self.ask_git(batch);
            for item in batch {
                let path = item.path(&self.scope.root);
                match item {
                    Candidate::Worktree(item) => self.remove_worktree(item),
                    Candidate::Directory(item) => self.remove_directory(item, &verified, &deleters),
                    Candidate::File(item) => self.remove_file(item, &verified),
                }
                .map_err(|error| {
                    let deleted = plural(deleted, "prior candidate", "prior candidates");
                    format!("stopped at {path:?}: {error}; {deleted} deleted")
                })?;
                deleted += 1;
                bytes += u128::from(item.bytes());
                report.emit(Event::Deleted {
                    path,
                    bytes: item.bytes(),
                    hint: match item {
                        Candidate::File(item) => Some(item.hint.label),
                        _ => None,
                    },
                })?;
            }
        }
        let mut compressed = 0usize;
        let mut reduced = 0_u128;
        for group in self.compressions.chunk_by(|a, b| a.exclude == b.exclude) {
            let Some(worktree) = &group[0].exclude else {
                continue;
            };
            let files = group
                .iter()
                .map(|item| self.scope.root.join(item.path.as_path()));
            let archives = files.map(|file| compression::destination(&file));
            if let Err(error) = vcs::exclude(worktree, archives) {
                eprintln!("warning: cannot add to the info/exclude of {worktree:?}: {error}");
            }
        }
        let mut rest = self.compressions.as_slice();
        while !rest.is_empty() {
            let sizes = rest.iter().map(|item| item.stamp.bytes);
            let length = batch_len(sizes, PACK_BATCH, PACK_BATCH_BYTES);
            let (batch, tail) = rest.split_at(length);
            rest = tail;
            let (done, result) = self.compress(batch);
            for (item, archive_bytes) in done {
                let path = item.path.as_path();
                report.emit(match archive_bytes {
                    Some(archive_bytes) => {
                        let saved = item.stamp.bytes.saturating_sub(archive_bytes);
                        compressed += 1;
                        reduced += u128::from(saved);
                        Event::Compressed { path, saved }
                    }
                    None => Event::NotCompressed { path },
                })?;
            }
            result?;
        }
        for (git_dir, _) in &self.packs {
            match self.pack(git_dir) {
                Ok(saved) => report.emit(Event::Packed {
                    path: git_dir,
                    saved,
                })?,
                // Nothing is lost, and the next repository may be fine.
                Err(error) => eprintln!("warning: {git_dir:?} stays as it is: {error}"),
            }
        }
        report.emit(Event::CleanSummary {
            deleted,
            bytes,
            compressed: self.compression_enabled.then_some(compressed),
            saved: self.compression_enabled.then_some(reduced),
        })
    }

    /// Read the indexes of the repositories of `batch` and start Git there, all in parallel.
    /// Each removal asks about its own path, and an error repeats there.
    fn ask_git(&self, batch: &[Candidate]) -> VerifiedWorktrees {
        let verified = VerifiedWorktrees::default();
        batch.par_iter().for_each(|item| {
            if !matches!(item, Candidate::Worktree(_)) {
                let root = &self.scope.root;
                verified.prepare(&root.join(item.path(root)));
            }
        });
        verified
    }

    fn remove_worktree(&self, item: &Measured) -> Result<()> {
        let scope = &self.scope;
        scope.revalidate()?;
        if protection::kept_by_ancestor(&scope.root)? {
            return Err(format!(
                "refusing to remove {:?}: {}",
                item.path(),
                Protection::KeepMarker
            )
            .into());
        }
        if !scope.reaches(item.owner())? || !scope.checkout_route(item.path()) {
            return Err(format!("Git worktree scope changed: {:?}", item.path()).into());
        }
        item.remove(&scope.root, scope.cutoff)
    }

    fn remove_directory(
        &self,
        item: &DirectoryCandidate,
        verified: &VerifiedWorktrees,
        deleters: &rayon::ThreadPool,
    ) -> Result<()> {
        let scope = &self.scope;
        let path = scope.recheck(&item.path, RouteTarget::Directory)?;
        if vcs::opaque_checkout(&path)? {
            return Err(format!("candidate is a Git checkout: {path:?}").into());
        }
        item.removal
            .revalidate(&scope.root, &path, verified, scope.cutoff)?;
        keep_modified(&path, || deleters.install(|| removal::remove_tree(&path)))
    }

    fn remove_file(&self, item: &FileCandidate, verified: &VerifiedWorktrees) -> Result<()> {
        let scope = &self.scope;
        let path = scope.recheck(&item.path, RouteTarget::File)?;
        let metadata = path.symlink_metadata()?;
        if !metadata.file_type().is_file()
            || Identity::from_metadata(&metadata) != item.identity
            || metadata.len() != item.bytes
            || rules::file::recognize(&path, &scope.root) != Some(item.hint)
        {
            return Err(format!("generated file candidate changed: {path:?}").into());
        }
        let protection = match protection::staleness(metadata.modified()?, scope.cutoff) {
            Some(reason) => Some(reason),
            None => verified.protection(&path)?,
        };
        if let Some(reason) = protection {
            return Err(format!("{path:?}: {reason}").into());
        }
        keep_modified(&path, || Ok(std::fs::remove_file(&path)?))
    }

    /// Compress `batch`. Returns the archive size of each file dealt with, or `None`
    /// when it did not pay off, and the first failure. After one, no other archive
    /// gets its name, but the sources of those that have it still go.
    fn compress<'a>(&self, batch: &'a [CompressionCandidate]) -> (Vec<Compressed<'a>>, Result<()>) {
        let at = |item: &CompressionCandidate| self.scope.root.join(item.path.as_path());
        let packed: Vec<Result<_>> = batch
            .par_iter()
            .map(|item| {
                let path = self.scope.recheck(&item.path, RouteTarget::File)?;
                compression::pack(&path, item.level, &item.stamp)
            })
            .collect();
        // Asked only now, so that no time passes between the answers and the changes.
        let verified = VerifiedWorktrees::default();
        let mut result = Ok(());
        let mut keep_first = |item, error: Box<dyn std::error::Error + Send + Sync>| {
            if result.is_ok() {
                result = Err(format!("compressing {:?}: {error}", at(item)).into());
            }
        };
        let mut published = Vec::new();
        for (item, packed) in batch.iter().zip(packed) {
            let publish = |packed: compression::Packed| {
                // Without its line in `info/exclude`, the archive would not be ignored.
                let dest = compression::destination(&at(item));
                if item.exclude.is_some()
                    && verified.protection(&dest)? == Some(Protection::NotIgnored)
                {
                    return Ok(None);
                }
                self.check_compression(item, &verified)?;
                packed.publish().map(Some)
            };
            match packed.and_then(|packed| packed.map_or(Ok(None), publish)) {
                Ok(file) => published.push((item, file)),
                Err(error) => {
                    keep_first(item, error);
                    break;
                }
            }
        }
        let mut done = Vec::new();
        let sync = || {
            compression::sync_dirs(
                published
                    .iter()
                    .filter_map(|(_, file)| Some(&*file.as_ref()?.path)),
            )
        };
        if let Err(error) = sync() {
            return (done, Err(format!("syncing archives: {error}").into()));
        }
        // Before the sources go, so that no crash leaves the loss of an archive unnoticed.
        let archived = published.iter().filter(|(_, file)| file.is_some());
        let archived = archived.map(|(item, _)| Record::Archived {
            path: item.path.as_path().into(),
            bytes: item.stamp.bytes,
        });
        let mut archived = archived.peekable();
        if archived.peek().is_some()
            && let Err(error) = log::append(&self.scope.root, archived)
        {
            return (done, Err(error));
        }
        // Asked again, as a file may have been added to Git during the slow sync.
        let verified = VerifiedWorktrees::default();
        for (item, file) in &published {
            let finish = |file: &compression::Published| {
                self.check_compression(item, &verified)?;
                file.finish()
            };
            match file.as_ref().map(finish).transpose() {
                Ok(bytes) => done.push((*item, bytes)),
                Err(error) => keep_first(item, error),
            }
        }
        (done, result.and_then(|()| Ok(sync()?)))
    }

    /// Pack the loose objects in `git_dir`, unless the repository came into use.
    fn pack(&self, git_dir: &Path) -> Result<u64> {
        let git_dir = self.scope.root.join(git_dir);
        let owner = git_dir.parent().ok_or("missing repository")?;
        self.scope.revalidate()?;
        let reached = self.scope.reaches(owner)?;
        let loose = reached.then(|| loose(owner, self.scope.cutoff)).flatten();
        vcs::loose::pack(owner, &loose.ok_or("it changed or is in use")?)
    }

    fn check_compression(
        &self,
        item: &CompressionCandidate,
        verified: &VerifiedWorktrees,
    ) -> Result<()> {
        let path = self.scope.recheck(&item.path, RouteTarget::File)?;
        if verified.protection(&path)?.is_some() {
            return Err("compression candidate is protected".into());
        }
        let dest = compression::destination(&path);
        if verified.protection(&dest)?.is_some() {
            return Err(format!("compression destination is protected: {dest:?}").into());
        }
        if compression::eligible::Stamp::read(&path)?.as_ref() != Some(&item.stamp) {
            return Err("compression candidate changed".into());
        }
        Ok(())
    }
}
