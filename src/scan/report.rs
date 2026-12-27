//! Preview and cleanup records, as aligned text lines or versioned JSON Lines.

use super::{LARGE, Plan, plan::Candidate};
use crate::{Result, protection::Protection};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::BTreeMap,
    fmt,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

/// In text, more than [`UNGROUPED`] outputs below this size with the same hint
/// share one row, so that they do not bury the large ones. So do files to
/// compress below [`LARGE`].
const SMALL: u64 = 1 << 20;
const UNGROUPED: usize = 3;

/// A path that stays, why, and its bytes if they were measured.
pub(super) type Protected = (PathBuf, Protection, Option<u64>);

/// Preview records that are not part of the [`Plan`], in discovery order.
#[derive(Default)]
pub(super) struct Preview {
    pub(super) protected: Vec<Protected>,
    /// Text always lists protected paths of this size.
    pub(super) large: u64,
    pub(super) reviews: Vec<(PathBuf, u64, Protection)>,
}

/// Writes scan records as text or as versioned JSON Lines.
pub(super) struct Reporter<W: Write> {
    writer: W,
    json: bool,
    verbose: bool,
    /// Reused buffer, so each JSON record reaches the writer in one write.
    line: Vec<u8>,
}

/// A byte count rendered with IEC units: `512 B`, `1.0 KiB`, `1.7 GiB`.
/// Honors width and alignment flags.
pub(super) struct Size(pub(super) u128);

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const UNITS: [&str; 8] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB", "ZiB", "YiB"];
        if self.0 < 1024 {
            return f.pad(&format!("{} B", self.0));
        }
        #[allow(clippy::cast_precision_loss)] // One decimal place is displayed.
        let mut value = self.0 as f64 / 1024.0;
        let mut unit = 0;
        // Promote values that would round up to 1024.0 of the current unit.
        while (value * 10.0).round() >= 10240.0 && unit + 1 < UNITS.len() {
            value /= 1024.0;
            unit += 1;
        }
        f.pad(&format!("{value:.1} {}", UNITS[unit]))
    }
}

pub(crate) fn plural(count: usize, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

/// Preserve native path units when a path cannot be represented as Unicode.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PathRecord<'a> {
    Text(Cow<'a, str>),
    #[cfg(unix)]
    UnixBytes(Cow<'a, [u8]>),
    #[cfg(windows)]
    WindowsWide(Vec<u16>),
}

impl<'a> From<&'a Path> for PathRecord<'a> {
    /// Borrow Unicode text or Unix bytes; preserve unpaired Windows surrogates as code units.
    fn from(path: &'a Path) -> Self {
        if let Some(text) = path.to_str() {
            return Self::Text(text.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Self::UnixBytes(path.as_os_str().as_bytes().into())
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            Self::WindowsWide(path.as_os_str().encode_wide().collect())
        }
    }
}

impl From<PathRecord<'_>> for PathBuf {
    fn from(record: PathRecord<'_>) -> Self {
        match record {
            // `/` separates on Windows too: spell it as Windows does.
            #[cfg(windows)]
            PathRecord::Text(text) => Path::new(&*text).components().collect(),
            #[cfg(unix)]
            PathRecord::Text(text) => text.into_owned().into(),
            #[cfg(unix)]
            PathRecord::UnixBytes(bytes) => {
                use std::os::unix::ffi::OsStringExt;
                std::ffi::OsString::from_vec(bytes.into_owned()).into()
            }
            #[cfg(windows)]
            PathRecord::WindowsWide(units) => {
                use std::os::windows::ffi::OsStringExt;
                std::ffi::OsString::from_wide(&units).into()
            }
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
    /// Text only: small rows with the same label and hint, named by the largest.
    Group {
        label: &'a str,
        what: &'a str,
        count: usize,
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        bytes: u64,
        hint: Cow<'a, str>,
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
        #[serde(skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
        reason: Protection,
    },
    Review {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        bytes: u64,
        reason: Protection,
    },
    Compress {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        bytes: u64,
        level: u8,
    },
    /// Loose Git objects.
    Pack {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        bytes: u64,
        objects: u64,
        /// Files that a killed Git left.
        temporary: usize,
    },
    Summary {
        candidates: usize,
        bytes: u128,
        #[serde(skip_serializing_if = "Option::is_none")]
        compression_candidates: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        compression_bytes: Option<u128>,
        protected: usize,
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
        saved: u64,
    },
    /// The archive was not worthwhile, so the file stays.
    NotCompressed {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
    },
    Packed {
        #[serde(serialize_with = "path_record")]
        path: &'a Path,
        saved: u64,
    },
    CleanSummary {
        deleted: usize,
        bytes: u128,
        #[serde(skip_serializing_if = "Option::is_none")]
        compressed: Option<usize>,
        /// Bytes saved by compression.
        #[serde(skip_serializing_if = "Option::is_none")]
        saved: Option<u128>,
    },
}

/// An `--older-than` duration in days, or in hours when not whole days.
struct Age(Duration);

impl fmt::Display for Age {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secs = self.0.as_secs();
        if secs.is_multiple_of(86400) {
            write!(f, "{}d", secs / 86400)
        } else {
            write!(f, "{}h", secs.div_ceil(3600))
        }
    }
}

impl fmt::Display for Event<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sized = |f: &mut fmt::Formatter<'_>, label: &str, bytes: u64, path: &Path| {
            // Labels are at most 10 wide and sizes at most 10; always keep a gap.
            write!(f, "{label:<10} {:>10}  {path:?}", Size(bytes.into()))
        };
        match self {
            Self::Candidate { path, bytes, hint } => {
                sized(f, "CANDIDATE", *bytes, path)?;
                write!(f, "  [{hint}]")
            }
            Self::Group {
                label,
                what,
                count,
                path,
                bytes,
                hint,
            } => {
                let size = Size((*bytes).into());
                write!(
                    f,
                    "{label:<10} {size:>10}  {count} {what} like {path:?}  [{hint}]"
                )
            }
            Self::Worktree {
                path,
                bytes,
                branch,
            } => {
                sized(f, "WORKTREE", *bytes, path)?;
                write!(f, "  [{}]", branch.escape_debug())
            }
            Self::Protected {
                path,
                bytes,
                reason,
            } => {
                match bytes {
                    Some(bytes) => sized(f, "PROTECTED", *bytes, path)?,
                    None => write!(f, "{:<10} {:>10}  {path:?}", "PROTECTED", "-")?,
                }
                write!(f, "  [{reason}]")
            }
            Self::Review {
                path,
                bytes,
                reason,
            } => {
                sized(f, "REVIEW", *bytes, path)?;
                write!(f, "  [{reason}]")
            }
            Self::Compress { path, bytes, level } => {
                sized(f, "COMPRESS", *bytes, path)?;
                write!(f, "  [level {level}]")
            }
            Self::Pack {
                path,
                bytes,
                objects,
                temporary,
            } => {
                sized(f, "PACK", *bytes, path)?;
                write!(f, "  [{objects} loose objects")?;
                if *temporary > 0 {
                    let files = plural(*temporary, "temporary file", "temporary files");
                    write!(f, ", {files} of a killed Git")?;
                }
                write!(f, "]")
            }
            Self::Summary {
                candidates,
                bytes,
                compression_candidates,
                compression_bytes,
                protected: _,
            } => {
                let candidates = plural(*candidates, "candidate", "candidates");
                write!(f, "{candidates}, {}", Size(*bytes))?;
                if let Some(count) = compression_candidates {
                    let count = plural(*count, "compression candidate", "compression candidates");
                    let bytes = Size(compression_bytes.unwrap_or_default());
                    write!(f, "\n{count}, {bytes}")?;
                }
                Ok(())
            }
            Self::Deleted { path, bytes, hint } => {
                sized(f, "DELETED", *bytes, path)?;
                match hint {
                    Some(hint) => write!(f, "  [{hint}]"),
                    None => Ok(()),
                }
            }
            Self::Compressed { path, saved } => {
                sized(f, "COMPRESSED", *saved, path)?;
                write!(f, "  [saved]")
            }
            Self::NotCompressed { path } => write!(f, "NOT COMPRESSED  {path:?}"),
            Self::Packed { path, saved } => {
                sized(f, "PACKED", *saved, path)?;
                write!(f, "  [saved]")
            }
            Self::CleanSummary {
                deleted,
                bytes,
                compressed,
                saved,
            } => {
                let mut lines = Vec::new();
                // A compression-only run need not report zero deletions.
                if *deleted > 0 || compressed.is_none() {
                    let deleted = plural(*deleted, "output", "outputs");
                    lines.push(format!("Deleted {deleted} ({}).", Size(*bytes)));
                }
                if let Some(count) = compressed {
                    let count = plural(*count, "file", "files");
                    let saved = Size(saved.unwrap_or_default());
                    lines.push(format!("Compressed {count} ({saved} saved)."));
                }
                f.write_str(&lines.join("\n"))
            }
        }
    }
}

impl<'a> Event<'a> {
    /// Describe a removable artifact or worktree.
    fn candidate(root: &Path, item: &'a Candidate) -> Self {
        let path = item.path(root);
        let bytes = item.bytes();
        match item {
            Candidate::Worktree(item) => Self::Worktree {
                path,
                bytes,
                branch: item.branch(),
            },
            Candidate::Directory(item) => Self::Candidate {
                path,
                bytes,
                hint: item.removal.hint(),
            },
            Candidate::File(item) => Self::Candidate {
                path,
                bytes,
                hint: item.hint.label,
            },
        }
    }
}

/// A sized record with its sort keys.
type Row<'a> = (u64, &'a Path, Event<'a>);

/// Largest first, ties by path.
fn sort(rows: &mut [Row<'_>]) {
    rows.sort_by_key(|&(bytes, path, _)| (Reverse(bytes), path.as_os_str()));
}

/// Merge sorted small rows by label and hint. Returns how many were merged.
fn group_small(rows: &mut Vec<Row<'_>>) -> usize {
    let mut small = BTreeMap::<_, Vec<Row<'_>>>::new();
    let mut grouped = 0;
    for row in std::mem::take(rows) {
        let key = match row.2 {
            Event::Candidate { hint, .. } if row.0 < SMALL => {
                ("CANDIDATE", "small outputs", Cow::from(hint))
            }
            Event::Compress { level, .. } if row.0 < LARGE => {
                ("COMPRESS", "files", format!("level {level}").into())
            }
            _ => {
                rows.push(row);
                continue;
            }
        };
        small.entry(key).or_default().push(row);
    }
    for ((label, what, hint), group) in small {
        let count = group.len();
        if count <= UNGROUPED {
            rows.extend(group);
            continue;
        }
        grouped += count;
        let bytes = group.iter().map(|row| row.0).sum();
        let path = group[0].1;
        let event = Event::Group {
            label,
            what,
            count,
            path,
            bytes,
            hint,
        };
        rows.push((bytes, path, event));
    }
    sort(rows);
    grouped
}

impl<W: Write> Reporter<W> {
    /// Create a reporter, writing to `writer` in text or JSON Lines format.
    pub(super) fn new(writer: W, json: bool, verbose: bool) -> Self {
        Self {
            writer,
            json,
            verbose,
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

    /// Write the preview: sized records largest first (ties by path), then totals.
    ///
    /// JSON always includes protected records, before the sized ones. Text lists
    /// them after the sized records, largest first. Unless verbose, it only counts
    /// the small and the recent ones, and groups small outputs.
    pub(super) fn preview(&mut self, plan: &Plan, preview: &Preview, age: Duration) -> Result<()> {
        let root = &plan.scope.root;
        let mut sized: Vec<_> = plan
            .candidates
            .iter()
            .map(|item| (item.bytes(), item.path(root), Event::candidate(root, item)))
            .chain(plan.compressions.iter().map(|item| {
                let (path, bytes) = (item.path.as_path(), item.stamp.bytes);
                let level = item.level;
                (bytes, path, Event::Compress { path, bytes, level })
            }))
            .chain(plan.packs.iter().map(|(path, loose)| {
                let event = Event::Pack {
                    path,
                    bytes: loose.bytes(),
                    objects: loose.objects,
                    temporary: loose.temporary.len(),
                };
                (loose.bytes(), path.as_path(), event)
            }))
            .chain(preview.reviews.iter().map(|(path, bytes, reason)| {
                let event = Event::Review {
                    path,
                    bytes: *bytes,
                    reason: *reason,
                };
                (*bytes, path.as_path(), event)
            }))
            .collect();
        sort(&mut sized);
        let brief = !self.json && !self.verbose;
        let grouped = if brief { group_small(&mut sized) } else { 0 };
        let mut protected: Vec<_> = preview.protected.iter().collect();
        if !self.json {
            protected.sort_by_key(|(.., bytes)| Reverse(*bytes));
        }
        let (recent, other): (Vec<_>, Vec<_>) = protected
            .iter()
            .partition(|(_, reason, _)| *reason == Protection::RecentlyModified);
        if brief {
            protected = other.clone();
            protected.retain(|(.., bytes)| bytes.is_some_and(|bytes| bytes >= preview.large));
        }
        let listed = protected.len();
        let mut protected = protected.into_iter().map(|(path, reason, bytes)| {
            let (reason, bytes) = (*reason, *bytes);
            Event::Protected {
                path,
                bytes,
                reason,
            }
        });

        if self.json {
            protected.try_for_each(|event| self.emit(event))?;
        }
        sized
            .into_iter()
            .try_for_each(|(_, _, event)| self.emit(event))?;
        if !self.json {
            protected.try_for_each(|event| self.emit(event))?;
        }
        self.emit(Event::Summary {
            candidates: plan.candidates.len(),
            bytes: plan.bytes(),
            compression_candidates: plan.compression_enabled.then_some(plan.compressions.len()),
            compression_bytes: plan.compression_enabled.then(|| plan.compression_bytes()),
            protected: preview.protected.len(),
        })?;
        let excludes = plan.compressions.iter().filter(|c| c.exclude.is_some());
        let excludes = excludes.count();
        if excludes > 0 && !self.json {
            let archives = plural(excludes, "archive", "archives");
            writeln!(self.writer, "{archives} to add to .git/info/exclude")?;
        }
        if brief {
            if grouped > 0 {
                writeln!(self.writer, "{grouped} grouped (use -v to list)")?;
            }
            // Fresh outputs are the usual first-run surprise; say how to include them.
            if !recent.is_empty() {
                let bytes = recent.iter().filter_map(|(.., bytes)| *bytes);
                writeln!(
                    self.writer,
                    "{} modified within {}, {} of outputs (use --older-than 0 to include)",
                    recent.len(),
                    Age(age),
                    Size(bytes.map(u128::from).sum())
                )?;
            }
            if other.len() > listed {
                let more = if listed > 0 { "more " } else { "" };
                let count = other.len() - listed;
                writeln!(self.writer, "{count} {more}protected (use -v to list)")?;
            }
        }
        self.writer.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        rules::file::Hint,
        scan::{plan::FileCandidate, scope::Scope},
    };

    fn plan(root: &Path, files: impl IntoIterator<Item = (PathBuf, u64)>) -> Plan {
        let metadata = root.metadata().unwrap();
        Plan {
            scope: Scope {
                root: root.to_owned(),
                checkout: None,
                worktrees: Default::default(),
                cutoff: crate::protection::Cutoff::new(std::time::Duration::ZERO),
            },
            candidates: files
                .into_iter()
                .map(|(path, bytes)| {
                    Candidate::File(FileCandidate {
                        path: path.try_into().unwrap(),
                        bytes,
                        identity: crate::fs::Identity::from_metadata(&metadata),
                        hint: Hint {
                            tool: "object",
                            label: "compiler object",
                        },
                    })
                })
                .collect(),
            compressions: Vec::new(),
            packs: Vec::new(),
            kept: Vec::new(),
            compression_enabled: false,
            json: false,
        }
    }

    fn render(plan: &Plan, preview: &Preview, json: bool, verbose: bool) -> String {
        let mut output = Vec::new();
        Reporter::new(&mut output, json, verbose)
            .preview(plan, preview, Duration::from_secs(7 * 86400))
            .unwrap();
        String::from_utf8(output).unwrap()
    }

    #[test]
    fn sizes_use_iec_units_with_one_decimal() {
        for (bytes, expected) in [
            (0, "0 B"),
            (512, "512 B"),
            (1023, "1023 B"),
            (1024, "1.0 KiB"),
            (1536, "1.5 KiB"),
            (1024 * 1024 - 1, "1.0 MiB"),
            (12 << 20, "12.0 MiB"),
            ((17 << 30) / 10, "1.7 GiB"),
            (u128::from(u64::MAX) + 1, "16.0 EiB"),
        ] {
            assert_eq!(Size(bytes).to_string(), expected);
        }
        assert_eq!(format!("{:>10}|", Size(512)), "     512 B|");
        // The widest size and widest label still keep a separating space.
        let widest = Event::Compressed {
            path: Path::new("x"),
            saved: 1023 * (1 << 20) + 900 * 1024,
        };
        assert_eq!(widest.to_string(), r#"COMPRESSED 1023.9 MiB  "x"  [saved]"#);
    }

    #[test]
    fn text_lines_match_the_documented_layout() {
        let path = Path::new("cli/target");
        let lines = [
            Event::Candidate {
                path,
                bytes: (17 << 30) / 10,
                hint: "cargo build",
            },
            Event::Worktree {
                path: Path::new("/abs/wt"),
                bytes: 12 << 20,
                branch: "topic",
            },
            Event::Compress {
                path,
                bytes: 80 << 20,
                level: 3,
            },
            Event::Review {
                path,
                bytes: 60 << 20,
                reason: Protection::LargeFile,
            },
            Event::Protected {
                path,
                bytes: None,
                reason: Protection::KeepMarker,
            },
            Event::Protected {
                path,
                bytes: Some(70 << 20),
                reason: Protection::ProjectManifest,
            },
            Event::Deleted {
                path,
                bytes: 512,
                hint: None,
            },
            Event::Compressed {
                path,
                saved: 12 << 20,
            },
            Event::NotCompressed { path },
        ]
        .map(|event| event.to_string());
        assert_eq!(
            lines,
            [
                r#"CANDIDATE     1.7 GiB  "cli/target"  [cargo build]"#,
                r#"WORKTREE     12.0 MiB  "/abs/wt"  [topic]"#,
                r#"COMPRESS     80.0 MiB  "cli/target"  [level 3]"#,
                r#"REVIEW       60.0 MiB  "cli/target"  [large file]"#,
                r#"PROTECTED           -  "cli/target"  [keep marker]"#,
                r#"PROTECTED    70.0 MiB  "cli/target"  [contains a project manifest]"#,
                r#"DELETED         512 B  "cli/target""#,
                r#"COMPRESSED   12.0 MiB  "cli/target"  [saved]"#,
                r#"NOT COMPRESSED  "cli/target""#,
            ]
        );
        let summary = Event::CleanSummary {
            deleted: 1,
            bytes: 1024,
            compressed: Some(2),
            saved: Some(0),
        };
        assert_eq!(
            summary.to_string(),
            "Deleted 1 output (1.0 KiB).\nCompressed 2 files (0 B saved)."
        );
    }

    #[test]
    fn text_preview_sorts_sized_records_and_summarizes_protected_paths() {
        let temp = tempfile::tempdir().unwrap();
        let plan = plan(
            temp.path(),
            [
                (PathBuf::from("b.o"), 10),
                (PathBuf::from("big.o"), 4096),
                (PathBuf::from("a.o"), 10),
            ],
        );
        let preview = Preview {
            protected: vec![
                (PathBuf::from("z"), Protection::KeepMarker, None),
                (PathBuf::from("y"), Protection::Virtualenv, Some(1023)),
                (PathBuf::from("x"), Protection::ReleaseBuild, Some(1024)),
                (PathBuf::from("w"), Protection::RecentlyModified, Some(2048)),
                (PathBuf::from("v"), Protection::RecentlyModified, Some(1024)),
            ],
            large: 1024,
            reviews: vec![(PathBuf::from("disk.iso"), 2048, Protection::LargeFile)],
        };
        assert_eq!(
            render(&plan, &preview, false, false),
            concat!(
                "CANDIDATE     4.0 KiB  \"big.o\"  [compiler object]\n",
                "REVIEW        2.0 KiB  \"disk.iso\"  [large file]\n",
                "CANDIDATE        10 B  \"a.o\"  [compiler object]\n",
                "CANDIDATE        10 B  \"b.o\"  [compiler object]\n",
                "PROTECTED     1.0 KiB  \"x\"  [holds a release or its debug symbols]\n",
                "3 candidates, 4.0 KiB\n",
                "2 modified within 7d, 3.0 KiB of outputs (use --older-than 0 to include)\n",
                "2 more protected (use -v to list)\n",
            )
        );
        let verbose = render(&plan, &preview, false, true);
        assert!(
            verbose.ends_with(concat!(
                "PROTECTED     2.0 KiB  \"w\"  [modified within --older-than]\n",
                "PROTECTED     1.0 KiB  \"x\"  [holds a release or its debug symbols]\n",
                "PROTECTED     1.0 KiB  \"v\"  [modified within --older-than]\n",
                "PROTECTED      1023 B  \"y\"  [virtualenv or Conda environment without a known way to recreate it]\n",
                "PROTECTED           -  \"z\"  [keep marker]\n",
                "3 candidates, 4.0 KiB\n",
            )),
            "{verbose}"
        );
    }

    #[test]
    fn brief_text_groups_more_than_three_small_outputs_with_one_hint() {
        let temp = tempfile::tempdir().unwrap();
        let sizes = [SMALL, SMALL - 1, 20, 30, 10];
        let files = |count| {
            let named = sizes.iter().enumerate();
            named
                .map(|(i, &bytes)| (PathBuf::from(format!("{i}.o")), bytes))
                .take(count)
        };
        let preview = Preview {
            reviews: vec![(PathBuf::from("notes"), 5, Protection::LargeFile)],
            ..Preview::default()
        };
        let five = plan(temp.path(), files(5));
        // The group outweighs the file that is just too large for it.
        assert_eq!(
            render(&five, &preview, false, false),
            concat!(
                "CANDIDATE     1.0 MiB  4 small outputs like \"1.o\"  [compiler object]\n",
                "CANDIDATE     1.0 MiB  \"0.o\"  [compiler object]\n",
                "REVIEW            5 B  \"notes\"  [large file]\n",
                "5 candidates, 2.0 MiB\n",
                "4 grouped (use -v to list)\n",
            )
        );
        for (plan, json, verbose) in [
            (&five, false, true),
            (&five, true, false),
            (&plan(temp.path(), files(4)), false, false),
        ] {
            let output = render(plan, &preview, json, verbose);
            assert_eq!(
                output.lines().count(),
                plan.candidates.len() + 2,
                "{output}"
            );
        }
    }

    #[test]
    fn json_preview_lists_protected_first_and_keeps_exact_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let mut plan = plan(
            temp.path(),
            [(PathBuf::from("a.o"), u64::MAX), (PathBuf::from("b.o"), 1)],
        );
        plan.compression_enabled = true;
        let preview = Preview {
            protected: vec![(PathBuf::from("kept"), Protection::KeepMarker, None)],
            ..Preview::default()
        };
        assert_eq!(
            render(&plan, &preview, true, false),
            concat!(
                r#"{"v":1,"type":"protected","path":{"text":"kept"},"reason":"keep_marker"}"#,
                "\n",
                r#"{"v":1,"type":"candidate","path":{"text":"a.o"},"bytes":18446744073709551615,"hint":"compiler object"}"#,
                "\n",
                r#"{"v":1,"type":"candidate","path":{"text":"b.o"},"bytes":1,"hint":"compiler object"}"#,
                "\n",
                r#"{"v":1,"type":"summary","candidates":2,"bytes":18446744073709551616,"compression_candidates":0,"compression_bytes":0,"protected":1}"#,
                "\n",
            )
        );
    }

    #[cfg(unix)]
    #[test]
    fn preview_orders_and_encodes_non_utf8_names_losslessly() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

        let temp = tempfile::tempdir().unwrap();
        // These names have the same lossy spelling. Use synthetic paths so the
        // test also works on Unix filesystems that reject malformed UTF-8.
        let plan = plan(
            temp.path(),
            [b"x\xff/output", b"x\xfe/output"]
                .map(|name| (Path::new(OsStr::from_bytes(name)).to_owned(), 1)),
        );
        let output = render(&plan, &Preview::default(), true, false);
        let rows: Vec<serde_json::Value> = output
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 3);
        for (row, byte) in rows.iter().zip([254, 255]) {
            assert_eq!(
                row["path"],
                serde_json::json!({"unix_bytes": [120, byte, 47, 111, 117, 116, 112, 117, 116]})
            );
        }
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
