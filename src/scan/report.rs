//! Text and JSON Lines reporting for scan results.

use super::{
    Plan, View,
    plan::{Candidate, Description},
    walker::Finding,
};
use crate::{Result, protection::Protection};
use serde::Serialize;
use std::{cmp::Reverse, collections::BTreeMap, ffi::OsStr, fmt, io::Write, path::Path};

/// Writes scan records as text or as versioned JSON Lines.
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

fn path_record<S: serde::Serializer>(
    path: &&Path,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    PathRecord::from(*path).serialize(serializer)
}

/// One output record. The JSON schema has exactly the fields required by each
/// type; [`fmt::Display`] renders the same record as a text line.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Event<'a> {
    Candidate {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        bytes: u64,
        hint: &'a str,
    },
    Worktree {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        bytes: u64,
        branch: &'a str,
    },
    Protected {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        reason: Protection,
    },
    Review {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        bytes: u64,
    },
    Compress {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        bytes: u64,
        level: u8,
    },
    Directory {
        #[serde(serialize_with = "path_record")]
        bucket: &'a Path,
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
    Deleted {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        bytes: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        hint: Option<&'a str>,
    },
    Compressed {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        #[serde(skip_serializing_if = "Option::is_none")]
        saved: Option<u64>,
    },
    CleanSummary {
        deleted: usize,
        bytes: u128,
        #[serde(skip_serializing_if = "Option::is_none")]
        compressed: Option<(usize, u128)>,
    },
}

impl fmt::Display for Event<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Candidate { path, bytes, hint } => {
                write!(f, "CANDIDATE {bytes:>12} B  {path:?}  [{hint}]")
            }
            Self::Worktree {
                path,
                bytes,
                branch,
            } => write!(f, "WORKTREE  {bytes:>12} B  {path:?}  [{branch}]"),
            Self::Protected { path, reason } => {
                write!(f, "PROTECTED                 {path:?}  [{reason}]")
            }
            Self::Review { path, bytes } => write!(f, "REVIEW    {bytes:>12} B  {path:?}"),
            Self::Compress { path, bytes, level } => {
                write!(f, "COMPRESS  {bytes:>12} B  {path:?}  [level {level}]")
            }
            Self::Directory {
                bucket,
                candidates,
                bytes,
            } => write!(
                f,
                "DIRECTORY {bytes:>12} B  {bucket:?}  [{candidates} candidates]"
            ),
            Self::Summary {
                candidates,
                bytes,
                compression_candidates,
                omitted,
                omitted_bytes,
            } => {
                write!(f, "{candidates} candidates, {bytes} logical bytes")?;
                if let Some(count) = compression_candidates {
                    write!(f, "\n{count} compression candidates")?;
                }
                if let (Some(count), Some(bytes)) = (omitted, omitted_bytes) {
                    write!(f, "\n{count} candidates omitted, {bytes} logical bytes")?;
                }
                Ok(())
            }
            Self::Deleted { path, bytes, hint } => {
                write!(f, "DELETED   {bytes:>12} B  {path:?}")?;
                match hint {
                    Some(hint) => write!(f, "  [{hint}]"),
                    None => Ok(()),
                }
            }
            Self::Compressed {
                path,
                saved: Some(saved),
            } => write!(f, "COMPRESSED {saved:>12} B saved  {path:?}"),
            Self::Compressed { path, saved: None } => {
                write!(f, "NOT COMPRESSED             {path:?}")
            }
            Self::CleanSummary {
                deleted,
                bytes,
                compressed,
            } => {
                let noun = if *deleted == 1 { "output" } else { "outputs" };
                write!(f, "Deleted {deleted} {noun} ({bytes} logical bytes).")?;
                if let Some((count, saved)) = compressed {
                    write!(
                        f,
                        "\nCompressed {count} files ({saved} logical bytes saved)."
                    )?;
                }
                Ok(())
            }
        }
    }
}

impl<'a> Event<'a> {
    /// Describe a removable artifact or worktree.
    pub(super) fn candidate(root: &Path, item: &'a Candidate) -> Self {
        let path = item.path(root);
        let bytes = item.bytes();
        match item.description() {
            Description::Artifact(hint) => Self::Candidate { path, bytes, hint },
            Description::Worktree(branch) => Self::Worktree {
                path,
                bytes,
                branch,
            },
        }
    }

    fn summary(candidates: usize, bytes: u128) -> Self {
        Self::Summary {
            candidates,
            bytes,
            compression_candidates: None,
            omitted: None,
            omitted_bytes: None,
        }
    }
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

    /// Write one record: a versioned JSON object or a text line.
    pub(super) fn emit(&mut self, event: Event<'_>) -> Result<()> {
        if !self.json {
            writeln!(self.writer, "{event}")?;
            return Ok(());
        }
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

    /// Report a discovery as soon as the walker finds it.
    pub(super) fn finding(&mut self, root: &Path, finding: &Finding<'_>) -> Result<()> {
        self.emit(match finding {
            Finding::Candidate(item) => Event::candidate(root, item),
            Finding::Compression(item) => Event::Compress {
                path: item.path.as_path(),
                bytes: item.stamp.bytes,
                level: item.level,
            },
            Finding::Protected { path, reason } => Event::Protected {
                path,
                reason: *reason,
            },
            Finding::Review { path, bytes } => Event::Review {
                path,
                bytes: *bytes,
            },
        })
    }

    /// Write deferred preview records, if any, followed by final totals.
    pub(super) fn finish(&mut self, plan: &Plan, view: View<'_>) -> Result<()> {
        match view {
            View::Clean => return Ok(()),
            View::Full => self.emit(Event::Summary {
                candidates: plan.candidates.len(),
                bytes: total_bytes(&plan.candidates),
                compression_candidates: plan.compression_enabled.then_some(plan.compressions.len()),
                omitted: None,
                omitted_bytes: None,
            })?,
            View::Largest(limit) => self.largest(plan, limit)?,
            View::ByDirectory => self.by_directory(plan)?,
            View::Selected(_) => {
                let bytes = self.preview(&plan.scope.root, &plan.candidates)?;
                self.emit(Event::summary(plan.candidates.len(), bytes))?;
            }
        }
        self.writer.flush()?;
        Ok(())
    }

    /// Report the highest-ranked candidates and the full totals for the omitted candidates.
    fn largest(&mut self, plan: &Plan, limit: usize) -> Result<()> {
        let root = &plan.scope.root;
        let mut largest = BTreeMap::new();
        let mut cutoff = None;
        for item in &plan.candidates {
            let rank = (Reverse(item.bytes()), item.path(root).as_os_str());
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
        self.emit(Event::Summary {
            candidates: shown,
            bytes: shown_bytes,
            compression_candidates: None,
            omitted: Some(plan.candidates.len() - shown),
            omitted_bytes: Some(total_bytes(&plan.candidates) - shown_bytes),
        })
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
        let mut total = 0;
        for (bucket, (candidates, bytes)) in buckets {
            self.emit(Event::Directory {
                bucket: Path::new(bucket),
                candidates,
                bytes,
            })?;
            total += bytes;
        }
        self.emit(Event::summary(plan.candidates.len(), total))
    }

    /// Write deferred candidates in preview order and total their logical bytes.
    fn preview<'a>(
        &mut self,
        root: &Path,
        candidates: impl IntoIterator<Item = &'a Candidate>,
    ) -> Result<u128> {
        let mut bytes = 0;
        for item in candidates {
            self.emit(Event::candidate(root, item))?;
            bytes += u128::from(item.bytes());
        }
        Ok(bytes)
    }
}

fn total_bytes(candidates: &[Candidate]) -> u128 {
    candidates.iter().map(|item| u128::from(item.bytes())).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_serializes_full_width_total() {
        let mut output = Vec::new();
        Reporter::new(&mut output, true)
            .emit(Event::summary(2, u128::from(u64::MAX) + 1))
            .unwrap();
        assert!(
            String::from_utf8(output)
                .unwrap()
                .contains("\"bytes\":18446744073709551616")
        );
    }

    #[test]
    fn largest_replaces_equal_ranks_and_counts_all_omitted_bytes() {
        use crate::{
            rules::file::Hint,
            scan::{plan::FileCandidate, projects::ScanScope},
        };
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
            .finish(&plan, View::Largest(1))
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
        use crate::{
            rules::file::Hint,
            scan::{plan::FileCandidate, projects::ScanScope},
        };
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
            .finish(&plan, View::ByDirectory)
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
