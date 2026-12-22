//! Confirm and apply a [`Plan`]. Discovery may be minutes old, so each
//! candidate is checked again immediately before it changes:
//!
//! ```text
//!  every candidate  checkout scope unchanged, no keep marker at or above it,
//!                   route from the root still free of links, boundaries,
//!                   Git metadata, and recognized outputs; a linked worktree
//!                   on it still registered to the same owner, and not locked
//!  worktree         still registered, clean, and inactive (Measured::remove)
//!  directory        not a checkout; same identity, rule, VCS status, size,
//!                   and age (Removal::revalidate)
//!  file             same identity, size, and rule; not recent; not protected
//!  compression      same stamp; neither name protected, at each commit point
//! ```
//!
//! Only what Git says is shared, because starting Git is slow: a batch of outputs
//! asks about all its members at once. Batches stay small so that little time
//! passes before the last of them is deleted.
//!
//! The first failure stops cleanup; earlier changes stand.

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
    rules,
    vcs::{self, VerifiedWorktrees, worktrees::Measured},
};
use rayon::prelude::*;
use std::io::{BufRead, Write};

/// Most outputs that share one view of their repositories.
const BATCH: usize = 16;

/// A batch ends once it holds this many bytes, so that its view is no older
/// than the time it takes to delete about one large output.
const BATCH_BYTES: u64 = 64 << 20;

/// On APFS, four threads delete about twice as fast as one; twelve only use
/// more processor time.
const DELETE_THREADS: usize = 4;

/// Ask `question` and read one answer line. Only `y` or `yes` (any case) agrees.
///
/// # Errors
/// Refuses to ask when the input is not a terminal, so piped or scripted runs
/// must opt in with `--yes`.
pub(crate) fn confirm(
    question: &str,
    mut input: impl BufRead,
    mut output: impl Write,
    is_terminal: bool,
) -> Result<bool> {
    if !is_terminal {
        return Err("refusing to change files without confirmation; rerun with --yes".into());
    }
    write!(output, "{question} [y/N] ")?;
    output.flush()?;
    let mut answer = String::new();
    if input.read_line(&mut answer)? == 0 {
        writeln!(output)?; // End of input: finish the prompt line.
    }
    let answer = answer.trim();
    Ok(answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes"))
}

/// The length of the next batch of `items`.
fn batch_len(items: &[Candidate]) -> usize {
    let mut bytes = 0_u64;
    let full = items.iter().take(BATCH).position(|item| {
        bytes = bytes.saturating_add(item.bytes());
        // Removing a worktree changes its repository.
        bytes >= BATCH_BYTES || matches!(item, Candidate::Worktree(_))
    });
    full.map_or(items.len().min(BATCH), |last| last + 1)
}

impl Plan {
    /// What to ask before applying this plan: what it deletes and compresses.
    pub(crate) fn question(&self) -> String {
        let outputs = plural(self.candidates.len(), "output", "outputs");
        let mut question = format!("Delete {outputs} ({})", Size(self.bytes()));
        if !self.compressions.is_empty() {
            let files = plural(self.compressions.len(), "file", "files");
            question.push_str(&format!(" and compress {files}"));
        }
        question.push('?');
        question
    }

    /// Everything this plan is about to change, for the log.
    fn records<'a>(&'a self) -> impl Iterator<Item = Record<'a>> {
        let root = &self.scope.root;
        let deleted = move |item: &'a Candidate| {
            let path = item.path(root).into();
            let hint = match item {
                Candidate::Directory(item) => item.removal.hint(),
                Candidate::File(item) => item.hint.label(),
                Candidate::Worktree(item) => {
                    return Record::Worktree {
                        path,
                        owner: display_path(root, item.owner()).into(),
                        branch: item.branch().into(),
                    };
                }
            };
            Record::Deleted {
                path,
                hint: hint.into(),
            }
        };
        let compressed = |item: &'a CompressionCandidate| Record::Compressed {
            path: item.path.as_path().into(),
        };
        let deleted = self.candidates.iter().map(deleted);
        deleted.chain(self.compressions.iter().map(compressed))
    }

    /// Record the plan, then revalidate and apply the candidates batch by
    /// batch, then compress. Reports each change as text, or as JSON Lines
    /// ending with a summary.
    ///
    /// # Errors
    /// Stops at the first failed check or deletion. Earlier deletions stand;
    /// a failed directory removal may itself be partial.
    pub(crate) fn delete(mut self) -> Result<()> {
        self.order_candidates();
        if !self.is_empty() {
            log::append(&self.scope.root, self.records())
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
            let (batch, tail) = rest.split_at(batch_len(rest));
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
                        Candidate::File(item) => Some(item.hint.label()),
                        _ => None,
                    },
                })?;
            }
        }
        let mut compressed = 0usize;
        let mut reduced = 0_u128;
        for item in &self.compressions {
            let path = item.path.as_path();
            report.emit(match self.compress(item)? {
                Some(archive_bytes) => {
                    let saved = item.stamp.bytes.saturating_sub(archive_bytes);
                    compressed += 1;
                    reduced += u128::from(saved);
                    Event::Compressed { path, saved }
                }
                None => Event::NotCompressed { path },
            })?;
        }
        report.emit(Event::CleanSummary {
            deleted,
            bytes,
            compressed: self.compression_enabled.then_some(compressed),
            saved: self.compression_enabled.then_some(reduced),
        })
    }

    /// Query the repositories of `batch` in parallel. The answers are only
    /// remembered here: each removal asks again, and an error repeats there.
    fn ask_git(&self, batch: &[Candidate]) -> VerifiedWorktrees {
        let verified = VerifiedWorktrees::default();
        batch.par_iter().for_each(|item| {
            let path = self.scope.root.join(item.path(&self.scope.root));
            if !matches!(item, Candidate::Worktree(_))
                && let Some(parent) = path.parent()
            {
                let _ = verified.protection(parent, &path);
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
        if Identity::from_metadata(&path.symlink_metadata()?) != item.identity {
            return Err(format!("candidate directory changed: {path:?}").into());
        }
        item.removal
            .revalidate(&scope.root, &path, verified, scope.cutoff)?;
        deleters.install(|| removal::remove_tree(&path))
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
        let parent = path.parent().ok_or("missing generated file parent")?;
        let protection = match protection::staleness(metadata.modified()?, scope.cutoff) {
            Some(reason) => Some(reason),
            None => verified.protection(parent, &path)?,
        };
        if let Some(reason) = protection {
            return Err(format!("{path:?}: {reason}").into());
        }
        std::fs::remove_file(path)?;
        Ok(())
    }

    /// Returns the archive size, or `None` when compression did not pay off.
    fn compress(&self, item: &CompressionCandidate) -> Result<Option<u64>> {
        let scope = &self.scope;
        let path = scope.root.join(item.path.as_path());
        let validate = || -> Result<()> {
            scope.recheck(&item.path, RouteTarget::File)?;
            let parent = path.parent().ok_or("missing compression parent")?;
            let verified = VerifiedWorktrees::default();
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
}

#[cfg(test)]
mod tests {
    use super::confirm;

    fn ask(answer: &str, is_terminal: bool) -> (Result<bool, String>, String) {
        let mut output = Vec::new();
        let result = confirm("Delete?", answer.as_bytes(), &mut output, is_terminal)
            .map_err(|error| error.to_string());
        (result, String::from_utf8(output).unwrap())
    }

    #[test]
    fn only_yes_proceeds() {
        for answer in ["y\n", "Y\n", "yes\n", "YES\r\n", "  yes  \n", "y"] {
            assert_eq!(ask(answer, true), (Ok(true), "Delete? [y/N] ".into()));
        }
        for answer in ["", "\n", "n\n", "no\n", "yess\n", "ye\n", "y y\n"] {
            assert_eq!(ask(answer, true).0, Ok(false), "{answer:?}");
        }
    }

    #[test]
    fn refuses_without_a_terminal() {
        assert_eq!(
            ask("y\n", false),
            (
                Err("refusing to change files without confirmation; rerun with --yes".into()),
                String::new()
            )
        );
    }
}
