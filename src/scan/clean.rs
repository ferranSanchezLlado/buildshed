//! Confirm and apply a [`Plan`]. Discovery may be minutes old, so each
//! candidate is checked again immediately before it changes:
//!
//! ```text
//!  every candidate  checkout scope unchanged, no keep marker at or above it,
//!                   route from the root still free of links, boundaries,
//!                   Git metadata, and recognized outputs
//!  worktree         still registered, clean, and inactive (Measured::remove)
//!  directory        not a checkout; same identity, rule, VCS status, size,
//!                   and age (Removal::apply)
//!  file             same identity, size, and rule; not recent; not protected
//!  compression      same stamp; neither name protected, at each commit point
//! ```
//!
//! The first failure stops cleanup; earlier changes stand.

use super::{
    Plan,
    plan::{Candidate, CompressionCandidate, DirectoryCandidate, FileCandidate},
    report::{Event, Reporter, Size, plural},
    scope::RouteTarget,
};
use crate::{
    Result, compression,
    fs::Identity,
    protection::{self, Protection},
    rules,
    vcs::{self, VerifiedWorktrees, worktrees::Measured},
};
use std::io::{BufRead, Write};

/// Ask `question` and read one answer line. Only `y` or `yes` (any case) agrees.
///
/// # Errors
/// Refuses to ask when the input is not a terminal, so piped or scripted runs
/// must opt in with `--yes`.
fn confirm(
    question: &str,
    mut input: impl BufRead,
    mut output: impl Write,
    is_terminal: bool,
) -> Result<bool> {
    if !is_terminal {
        return Err("refusing to delete without confirmation; rerun with --yes".into());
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

impl Plan {
    /// Ask whether to apply this plan, describing what it deletes and compresses.
    pub(crate) fn confirm(
        &self,
        input: impl BufRead,
        output: impl Write,
        is_terminal: bool,
    ) -> Result<bool> {
        let outputs = plural(self.candidates.len(), "output", "outputs");
        let mut question = format!("Delete {outputs} ({})", Size(self.bytes()));
        if !self.compressions.is_empty() {
            let files = plural(self.compressions.len(), "file", "files");
            question.push_str(&format!(" and compress {files}"));
        }
        question.push('?');
        confirm(&question, input, output, is_terminal)
    }

    /// Revalidate and apply each candidate in turn, then compress.
    ///
    /// # Errors
    /// Stops at the first failed check or deletion. Earlier deletions stand;
    /// a failed directory removal may itself be partial.
    pub(crate) fn delete(mut self) -> Result<()> {
        self.order_candidates();
        let mut report = Reporter::new(std::io::stdout().lock(), false, false);
        let mut bytes = 0_u128;
        for (deleted, item) in self.candidates.iter().enumerate() {
            let path = item.path(&self.scope.root);
            match item {
                Candidate::Worktree(item) => self.remove_worktree(item),
                Candidate::Directory(item) => self.remove_directory(item),
                Candidate::File(item) => self.remove_file(item),
            }
            .map_err(|err| {
                let deleted = super::report::plural(deleted, "prior candidate", "prior candidates");
                format!("stopped at {path:?}: {err}; {deleted} deleted")
            })?;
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
        let mut compressed = 0usize;
        let mut reduced = 0_u128;
        for item in &self.compressions {
            let saved = self
                .compress(item)?
                .map(|archive_bytes| item.stamp.bytes.saturating_sub(archive_bytes));
            if let Some(saved) = saved {
                compressed += 1;
                reduced += u128::from(saved);
            }
            report.emit(Event::Compressed {
                path: item.path.as_path(),
                saved,
            })?;
        }
        report.emit(Event::CleanSummary {
            deleted: self.candidates.len(),
            bytes,
            compressed: self.compression_enabled.then_some((compressed, reduced)),
        })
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
        // The owning project must still be reachable without encountering a
        // different checkout, recognized output, or filesystem boundary.
        let explicit_owner = scope
            .linked_root
            .as_ref()
            .map(|linked| linked.owner.as_path());
        if (Some(item.owner()) != explicit_owner
            && item.owner() != scope.root
            && (!item.owner().starts_with(&scope.root) || !scope.checkout_route(item.owner())))
            || !scope.checkout_route(item.path())
        {
            return Err(format!("Git worktree scope changed: {:?}", item.path()).into());
        }
        item.remove(&scope.root, scope.cutoff)
    }

    fn remove_directory(&self, item: &DirectoryCandidate) -> Result<()> {
        let scope = &self.scope;
        let path = scope.recheck(&item.path, RouteTarget::Directory)?;
        if vcs::opaque_checkout(&path)? {
            return Err(format!("candidate is a Git checkout: {path:?}").into());
        }
        if Identity::from_metadata(&path.symlink_metadata()?) != item.identity {
            return Err(format!("candidate directory changed: {path:?}").into());
        }
        item.removal.apply(&scope.root, &path, scope.cutoff)
    }

    fn remove_file(&self, item: &FileCandidate) -> Result<()> {
        let scope = &self.scope;
        let path = scope.recheck(&item.path, RouteTarget::File)?;
        let parent = path.parent().ok_or("missing generated file parent")?;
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
            None => VerifiedWorktrees::default().protection(parent, &path)?,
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
                Err("refusing to delete without confirmation; rerun with --yes".into()),
                String::new()
            )
        );
    }
}
