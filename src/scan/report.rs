//! Text and JSON Lines reporting for scan results.

use super::{
    Output, Plan,
    plan::{Candidate, Description},
    walker::Finding,
};
use crate::{Result, protection::Protection};
use serde::Serialize;
use std::{cmp::Reverse, collections::BTreeMap, ffi::OsStr, io::Write, path::Path};

/// Writes scan records in the selected output format.
pub(super) struct Reporter<W: Write> {
    writer: W,
    json: bool,
    line: Vec<u8>,
}

/// Preserve native path units when a path cannot be represented as Unicode.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum PathRecord<'a> {
    Text(&'a str),
    #[cfg(unix)]
    UnixBytes(&'a [u8]),
    #[cfg(windows)]
    WindowsWide(Vec<u16>),
}

impl<'a> From<&'a Path> for PathRecord<'a> {
    /// Borrow Unicode text or Unix bytes; preserve unpaired Windows surrogates as code units.
    fn from(path: &'a Path) -> Self {
        if let Some(text) = path.to_str() {
            return Self::Text(text);
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Self::UnixBytes(path.as_os_str().as_bytes())
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            Self::WindowsWide(path.as_os_str().encode_wide().collect())
        }
    }
}

/// The wire schema: each record has exactly the fields required by its type.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Event<'a> {
    Candidate {
        path: PathRecord<'a>,
        bytes: u64,
        hint: &'a str,
    },
    Worktree {
        path: PathRecord<'a>,
        bytes: u64,
        branch: &'a str,
    },
    Protected {
        path: PathRecord<'a>,
        reason: Protection,
    },
    Review {
        path: PathRecord<'a>,
        bytes: u64,
    },
    Compress {
        path: PathRecord<'a>,
        bytes: u64,
        level: u8,
    },
    Directory {
        bucket: PathRecord<'a>,
        candidates: usize,
        bytes: u128,
    },
    Summary {
        candidates: usize,
        bytes: u128,
        #[serde(skip_serializing_if = "Option::is_none")]
        compression_candidates: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        omitted: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        omitted_bytes: Option<u128>,
    },
}

impl<W: Write> Reporter<W> {
    /// Create a reporter, writing to `writer` in text or JSON Lines format.
    pub(super) fn new(writer: W, json: bool) -> Self {
        Self {
            writer,
            json,
            line: Vec::new(),
        }
    }

    /// Report a discovery as soon as the walker finds it.
    pub(super) fn finding(&mut self, root: &Path, finding: &Finding<'_>) -> Result<()> {
        match finding {
            Finding::Candidate(item) => self.candidate(root, item),
            Finding::Compression(item) => {
                self.compress(item.path.as_path(), item.stamp.bytes, item.level)
            }
            Finding::Protected { path, reason } => self.protected(path, *reason),
            Finding::Review { path, bytes } => self.review(path, *bytes),
        }
    }

    /// Write deferred preview records, if any, followed by final totals.
    pub(super) fn finish(&mut self, plan: &Plan, output: Output<'_>) -> Result<()> {
        let count = plan.candidates.len();
        let root = &plan.scope.root;
        match output {
            Output::Clean => Ok(()),
            Output::Full { .. } => self.summary(
                count,
                plan.candidates
                    .iter()
                    .map(|item| u128::from(item.bytes()))
                    .sum(),
                plan.compression_enabled.then_some(plan.compressions.len()),
                None,
            ),
            Output::Largest { limit, .. } => self.largest(plan, limit),
            Output::ByDirectory { .. } => self.by_directory(plan),
            Output::Selected(_) => {
                let bytes = self.preview(root, &plan.candidates)?;
                self.summary(count, bytes, None, None)
            }
        }
    }

    /// Report the highest-ranked candidates and the full totals for the omitted candidates.
    fn largest(&mut self, plan: &Plan, limit: usize) -> Result<()> {
        let root = &plan.scope.root;
        let mut largest = BTreeMap::new();
        let mut total_bytes = 0u128;
        let mut cutoff = None;
        for item in &plan.candidates {
            let bytes = item.bytes();
            total_bytes += u128::from(bytes);
            let rank = (Reverse(bytes), item.path(root).as_os_str());
            // Only strictly worse ranks can skip the map: an equal rank replaces its entry.
            if cutoff.is_some_and(|last| rank > last) {
                continue;
            }
            largest.insert(rank, item);
            if largest.len() > limit {
                largest.pop_last();
            }
            if largest.len() == limit {
                cutoff = largest.last_key_value().map(|(last, _)| *last);
            }
        }
        let shown = largest.len();
        let shown_bytes = self.preview(root, largest.into_values())?;
        self.summary(
            shown,
            shown_bytes,
            None,
            Some((plan.candidates.len() - shown, total_bytes - shown_bytes)),
        )
    }

    /// Group removal candidates by their first containing directory, using only plan paths.
    fn by_directory(&mut self, plan: &Plan) -> Result<()> {
        let mut buckets = BTreeMap::<&OsStr, (usize, u128)>::new();
        for item in &plan.candidates {
            let path = item.path(&plan.scope.root);
            let bucket = if path.is_absolute() {
                // An external worktree gets its own bucket.
                path.as_os_str()
            } else {
                path.parent()
                    .and_then(|parent| parent.iter().next())
                    .unwrap_or(OsStr::new("."))
            };
            let (count, bytes) = buckets.entry(bucket).or_default();
            *count += 1;
            *bytes += u128::from(item.bytes());
        }

        let mut buckets: Vec<_> = buckets.into_iter().collect();
        buckets.sort_unstable_by_key(|&(bucket, (_, bytes))| (Reverse(bytes), bucket));
        let mut total_bytes = 0;
        for (bucket, (candidates, bytes)) in buckets {
            let bucket = Path::new(bucket);
            if self.json {
                self.json_line(Event::Directory {
                    bucket: bucket.into(),
                    candidates,
                    bytes,
                })?;
            } else {
                writeln!(
                    self.writer,
                    "DIRECTORY {bytes:>12} B  {bucket:?}  [{candidates} candidates]"
                )?;
            }
            total_bytes += bytes;
        }
        self.summary(plan.candidates.len(), total_bytes, None, None)
    }

    /// Write deferred candidates in preview order and total their logical bytes.
    fn preview<'a>(
        &mut self,
        root: &Path,
        candidates: impl IntoIterator<Item = &'a Candidate>,
    ) -> Result<u128> {
        let mut bytes = 0;
        for item in candidates {
            self.candidate(root, item)?;
            bytes += u128::from(item.bytes());
        }
        Ok(bytes)
    }

    /// Write one versioned JSON object followed by a line terminator.
    fn json_line(&mut self, event: Event<'_>) -> Result<()> {
        #[derive(Serialize)]
        struct Record<'a> {
            v: u8,
            #[serde(flatten)]
            event: Event<'a>,
        }
        self.line.clear();
        serde_json::to_writer(&mut self.line, &Record { v: 1, event })?;
        self.line.push(b'\n');
        self.writer.write_all(&self.line)?;
        Ok(())
    }

    /// Report a removable artifact or worktree.
    fn candidate(&mut self, root: &Path, item: &Candidate) -> Result<()> {
        let path = item.path(root);
        let bytes = item.bytes();
        let detail = item.description();
        if self.json {
            let path = path.into();
            self.json_line(match detail {
                Description::Artifact(hint) => Event::Candidate { path, bytes, hint },
                Description::Worktree(branch) => Event::Worktree {
                    path,
                    bytes,
                    branch,
                },
            })
        } else {
            let (label, detail) = match detail {
                Description::Artifact(hint) => ("CANDIDATE", hint),
                Description::Worktree(branch) => ("WORKTREE", branch),
            };
            writeln!(
                self.writer,
                "{label:<9} {bytes:>12} B  {path:?}  [{detail}]"
            )?;
            Ok(())
        }
    }

    /// Report why a path is protected from cleanup.
    fn protected(&mut self, path: &Path, reason: Protection) -> Result<()> {
        if self.json {
            self.json_line(Event::Protected {
                path: path.into(),
                reason,
            })
        } else {
            writeln!(
                self.writer,
                "PROTECTED                 {path:?}  [{reason}]"
            )?;
            Ok(())
        }
    }

    /// Report a file selected for review.
    fn review(&mut self, path: &Path, bytes: u64) -> Result<()> {
        if self.json {
            self.json_line(Event::Review {
                path: path.into(),
                bytes,
            })
        } else {
            writeln!(self.writer, "REVIEW    {bytes:>12} B  {path:?}")?;
            Ok(())
        }
    }

    /// Report a file selected for compression.
    fn compress(&mut self, path: &Path, bytes: u64, level: u8) -> Result<()> {
        if self.json {
            self.json_line(Event::Compress {
                path: path.into(),
                bytes,
                level,
            })
        } else {
            writeln!(
                self.writer,
                "COMPRESS  {bytes:>12} B  {path:?}  [level {level}]"
            )?;
            Ok(())
        }
    }

    /// Report final totals and flush the output.
    fn summary(
        &mut self,
        candidates: usize,
        bytes: u128,
        compression_candidates: Option<usize>,
        omitted: Option<(usize, u128)>,
    ) -> Result<()> {
        if self.json {
            self.json_line(Event::Summary {
                candidates,
                bytes,
                compression_candidates,
                omitted: omitted.map(|(count, _)| count),
                omitted_bytes: omitted.map(|(_, bytes)| bytes),
            })?;
        } else {
            writeln!(
                self.writer,
                "{candidates} candidates, {bytes} logical bytes"
            )?;
            if let Some(count) = compression_candidates {
                writeln!(self.writer, "{count} compression candidates")?;
            }
            if let Some((count, bytes)) = omitted {
                writeln!(
                    self.writer,
                    "{count} candidates omitted, {bytes} logical bytes"
                )?;
            }
        }
        self.writer.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_serializes_full_width_total() {
        let mut output = Vec::new();
        Reporter::new(&mut output, true)
            .summary(2, u128::from(u64::MAX) + 1, None, None)
            .unwrap();
        assert!(
            String::from_utf8(output)
                .unwrap()
                .contains("\"bytes\":18446744073709551616")
        );
    }

    #[test]
    fn largest_replaces_equal_ranks_and_counts_all_omitted_bytes() {
        use crate::scan::{build_files::Hint, plan::FileCandidate, projects::ScanScope};
        use std::{path::PathBuf, time::SystemTime};

        let temp = tempfile::tempdir().unwrap();
        let metadata = temp.path().metadata().unwrap();
        let candidates = [
            ("z.o", u64::MAX, Hint::CompilerObject),
            ("small.o", 1, Hint::CompilerObject),
            ("a.o", u64::MAX, Hint::CompilerObject),
            ("a.o", u64::MAX, Hint::NinjaLog),
        ]
        .into_iter()
        .map(|(path, bytes, hint)| {
            Candidate::File(FileCandidate {
                path: PathBuf::from(path).try_into().unwrap(),
                bytes,
                identity: crate::fs::Identity::from_metadata(&metadata),
                hint,
            })
        })
        .collect();
        let plan = Plan {
            scope: ScanScope {
                root: temp.path().to_owned(),
                linked_root: None,
                worktree_cutoff: SystemTime::UNIX_EPOCH,
            },
            candidates,
            compressions: Vec::new(),
            compression_enabled: false,
        };
        let mut output = Vec::new();
        Reporter::new(&mut output, true)
            .finish(
                &plan,
                Output::Largest {
                    json: true,
                    limit: 1,
                },
            )
            .unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            concat!(
                r#"{"v":1,"type":"candidate","path":{"text":"a.o"},"bytes":18446744073709551615,"hint":"Ninja build log"}"#,
                "\n",
                r#"{"v":1,"type":"summary","candidates":1,"bytes":18446744073709551615,"omitted":3,"omitted_bytes":36893488147419103231}"#,
                "\n",
            )
        );
    }

    #[cfg(unix)]
    #[test]
    fn invalid_utf8_is_preserved_without_filesystem_support() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let name = OsStr::from_bytes(b"x\xff");
        assert_eq!(
            serde_json::to_string(&PathRecord::from(Path::new(name))).unwrap(),
            r#"{"unix_bytes":[120,255]}"#
        );
    }

    #[cfg(unix)]
    #[test]
    fn directory_preview_groups_and_orders_non_utf8_names_losslessly() {
        use crate::scan::{build_files::Hint, plan::FileCandidate, projects::ScanScope};
        use std::{os::unix::ffi::OsStrExt, time::SystemTime};

        let temp = tempfile::tempdir().unwrap();
        let metadata = temp.path().metadata().unwrap();
        // These names have the same lossy spelling. Use synthetic paths so the
        // test also works on Unix filesystems that reject malformed UTF-8.
        let candidates = [
            (b"x\xff/one/output", u64::MAX),
            (b"x\xfe/one/output", u64::MAX),
            (b"x\xff/two/output", 1),
            (b"x\xfe/two/output", 1),
        ]
        .into_iter()
        .map(|(path, bytes)| {
            Candidate::File(FileCandidate {
                path: Path::new(OsStr::from_bytes(path))
                    .to_owned()
                    .try_into()
                    .unwrap(),
                bytes,
                identity: crate::fs::Identity::from_metadata(&metadata),
                hint: Hint::CompilerObject,
            })
        })
        .collect();
        let plan = Plan {
            scope: ScanScope {
                root: temp.path().to_owned(),
                linked_root: None,
                worktree_cutoff: SystemTime::UNIX_EPOCH,
            },
            candidates,
            compressions: Vec::new(),
            compression_enabled: false,
        };
        let mut output = Vec::new();
        Reporter::new(&mut output, true)
            .finish(&plan, Output::ByDirectory { json: true })
            .unwrap();
        let output = String::from_utf8(output).unwrap();
        let lines: Vec<_> = output.lines().collect();
        assert_eq!(lines.len(), 3);
        for (line, byte) in lines[..2].iter().zip([254, 255]) {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(row["type"], "directory");
            assert_eq!(
                row["bucket"],
                serde_json::json!({"unix_bytes": [120, byte]})
            );
            assert_eq!(row["candidates"], 2);
            assert!(line.contains("\"bytes\":18446744073709551616"));
        }
        assert!(lines[2].contains("\"bytes\":36893488147419103232"));
    }

    #[cfg(windows)]
    #[test]
    fn malformed_windows_path_uses_wide_units() {
        use std::os::windows::ffi::OsStringExt;
        let name = std::ffi::OsString::from_wide(&[0xD800]);
        let encoded = serde_json::to_string(&PathRecord::from(Path::new(&name))).unwrap();
        assert_eq!(encoded, r#"{"windows_wide":[55296]}"#);
    }
}
