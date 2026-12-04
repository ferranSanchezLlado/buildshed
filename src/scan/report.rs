//! Text and JSON Lines reporting for scan results.

use super::{
    Plan,
    plan::{Candidate, Description},
};
use crate::{Result, protection::Protection};
use serde::Serialize;
use std::{
    cmp::Reverse,
    ffi::OsStr,
    fmt,
    io::Write,
    path::{Path, PathBuf},
};

/// Preview records that are not part of the [`Plan`], in discovery order.
#[derive(Default)]
pub(super) struct Preview {
    pub(super) protected: Vec<(PathBuf, Protection)>,
    pub(super) reviews: Vec<(PathBuf, u64)>,
}

/// Writes scan records as text or as versioned JSON Lines.
pub(super) struct Reporter<W: Write> {
    writer: W,
    json: bool,
    verbose: bool,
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

fn plural(count: usize, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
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
    Summary {
        candidates: usize,
        bytes: u128,
        #[serde(skip_serializing_if = "Option::is_none")]
        compression_candidates: Option<usize>,
        protected: usize,
        /// Protected paths were listed, so the text summary omits the `-v` hint.
        #[serde(skip)]
        listed: bool,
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
        let sized = |f: &mut fmt::Formatter<'_>, label: &str, bytes: u64, path: &Path| {
            write!(f, "{label:<9}{:>10}  {path:?}", Size(bytes.into()))
        };
        match self {
            Self::Candidate { path, bytes, hint } => {
                sized(f, "CANDIDATE", *bytes, path)?;
                write!(f, "  [{hint}]")
            }
            Self::Worktree {
                path,
                bytes,
                branch,
            } => {
                sized(f, "WORKTREE", *bytes, path)?;
                write!(f, "  [{branch}]")
            }
            Self::Protected { path, reason } => write!(f, "PROTECTED  {path:?}  [{reason}]"),
            Self::Review { path, bytes } => sized(f, "REVIEW", *bytes, path),
            Self::Compress { path, bytes, level } => {
                sized(f, "COMPRESS", *bytes, path)?;
                write!(f, "  [level {level}]")
            }
            Self::Summary {
                candidates,
                bytes,
                compression_candidates,
                protected,
                listed,
            } => {
                let candidates = plural(*candidates, "candidate", "candidates");
                write!(f, "{candidates}, {}", Size(*bytes))?;
                if let Some(count) = compression_candidates {
                    let count = plural(*count, "compression candidate", "compression candidates");
                    write!(f, "\n{count}")?;
                }
                if *protected > 0 && !listed {
                    write!(f, "\n{protected} protected (use -v to list)")?;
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
            Self::Compressed {
                path,
                saved: Some(saved),
            } => write!(f, "COMPRESSED{:>10} saved  {path:?}", Size((*saved).into())),
            Self::Compressed { path, saved: None } => write!(f, "NOT COMPRESSED  {path:?}"),
            Self::CleanSummary {
                deleted,
                bytes,
                compressed,
            } => {
                let deleted = plural(*deleted, "output", "outputs");
                write!(f, "Deleted {deleted} ({}).", Size(*bytes))?;
                if let Some((count, saved)) = compressed {
                    let count = plural(*count, "file", "files");
                    write!(f, "\nCompressed {count} ({} saved).", Size(*saved))?;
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

    /// Preview order for sized records: largest first, ties by path.
    fn rank(&self) -> (Reverse<u64>, &OsStr) {
        match self {
            Self::Candidate { path, bytes, .. }
            | Self::Worktree { path, bytes, .. }
            | Self::Review { path, bytes }
            | Self::Compress { path, bytes, .. }
            | Self::Deleted { path, bytes, .. } => (Reverse(*bytes), path.as_os_str()),
            Self::Protected { path, .. } | Self::Compressed { path, .. } => {
                (Reverse(0), path.as_os_str())
            }
            Self::Summary { .. } | Self::CleanSummary { .. } => (Reverse(0), OsStr::new("")),
        }
    }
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
        serde_json::to_writer(&mut self.line, &Record { v: 2, event })?;
        self.line.push(b'\n');
        self.writer.write_all(&self.line)?;
        Ok(())
    }

    /// Write the preview: sized records largest first, protected paths, then totals.
    ///
    /// JSON always includes protected records, before the sized ones; text lists
    /// them after the sized records and only when verbose.
    pub(super) fn preview(&mut self, plan: &Plan, preview: &Preview) -> Result<()> {
        let root = &plan.scope.root;
        let mut sized: Vec<_> = plan
            .candidates
            .iter()
            .map(|item| Event::candidate(root, item))
            .chain(plan.compressions.iter().map(|item| Event::Compress {
                path: item.path.as_path(),
                bytes: item.stamp.bytes,
                level: item.level,
            }))
            .chain(preview.reviews.iter().map(|(path, bytes)| Event::Review {
                path,
                bytes: *bytes,
            }))
            .collect();
        sized.sort_by(|a, b| a.rank().cmp(&b.rank()));
        let protected = || {
            preview
                .protected
                .iter()
                .map(|(path, reason)| Event::Protected {
                    path,
                    reason: *reason,
                })
        };

        if self.json {
            protected().try_for_each(|event| self.emit(event))?;
        }
        sized.into_iter().try_for_each(|event| self.emit(event))?;
        let listed = self.json || self.verbose;
        if !self.json && self.verbose {
            protected().try_for_each(|event| self.emit(event))?;
        }
        self.emit(Event::Summary {
            candidates: plan.candidates.len(),
            bytes: plan.bytes(),
            compression_candidates: plan.compression_enabled.then_some(plan.compressions.len()),
            protected: preview.protected.len(),
            listed,
        })?;
        self.writer.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        rules::file::Hint,
        scan::{plan::FileCandidate, projects::ScanScope},
    };
    use std::time::SystemTime;

    fn plan(root: &Path, files: impl IntoIterator<Item = (PathBuf, u64)>) -> Plan {
        let metadata = root.metadata().unwrap();
        Plan {
            scope: ScanScope {
                root: root.to_owned(),
                linked_root: None,
                worktree_cutoff: SystemTime::UNIX_EPOCH,
            },
            candidates: files
                .into_iter()
                .map(|(path, bytes)| {
                    Candidate::File(FileCandidate {
                        path: path.try_into().unwrap(),
                        bytes,
                        identity: crate::fs::Identity::from_metadata(&metadata),
                        hint: Hint::CompilerObject,
                    })
                })
                .collect(),
            compressions: Vec::new(),
            compression_enabled: false,
        }
    }

    fn render(plan: &Plan, preview: &Preview, json: bool, verbose: bool) -> String {
        let mut output = Vec::new();
        Reporter::new(&mut output, json, verbose)
            .preview(plan, preview)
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
            },
            Event::Protected {
                path,
                reason: Protection::KeepMarker,
            },
            Event::Deleted {
                path,
                bytes: 512,
                hint: None,
            },
            Event::Compressed {
                path,
                saved: Some(12 << 20),
            },
            Event::Compressed { path, saved: None },
        ]
        .map(|event| event.to_string());
        assert_eq!(
            lines,
            [
                r#"CANDIDATE   1.7 GiB  "cli/target"  [cargo build]"#,
                r#"WORKTREE   12.0 MiB  "/abs/wt"  [topic]"#,
                r#"COMPRESS   80.0 MiB  "cli/target"  [level 3]"#,
                r#"REVIEW     60.0 MiB  "cli/target""#,
                r#"PROTECTED  "cli/target"  [keep marker]"#,
                r#"DELETED       512 B  "cli/target""#,
                r#"COMPRESSED  12.0 MiB saved  "cli/target""#,
                r#"NOT COMPRESSED  "cli/target""#,
            ]
        );
        let summary = Event::CleanSummary {
            deleted: 1,
            bytes: 1024,
            compressed: Some((2, 0)),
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
                (PathBuf::from("z"), Protection::KeepMarker),
                (PathBuf::from("y"), Protection::TrackedFiles),
            ],
            reviews: vec![(PathBuf::from("disk.iso"), 2048)],
        };
        assert_eq!(
            render(&plan, &preview, false, false),
            concat!(
                "CANDIDATE   4.0 KiB  \"big.o\"  [compiler object]\n",
                "REVIEW      2.0 KiB  \"disk.iso\"\n",
                "CANDIDATE      10 B  \"a.o\"  [compiler object]\n",
                "CANDIDATE      10 B  \"b.o\"  [compiler object]\n",
                "3 candidates, 4.0 KiB\n",
                "2 protected (use -v to list)\n",
            )
        );
        let verbose = render(&plan, &preview, false, true);
        assert!(
            verbose.ends_with(concat!(
                "PROTECTED  \"z\"  [keep marker]\n",
                "PROTECTED  \"y\"  [contains tracked files]\n",
                "3 candidates, 4.0 KiB\n",
            )),
            "{verbose}"
        );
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
            protected: vec![(PathBuf::from("kept"), Protection::KeepMarker)],
            reviews: Vec::new(),
        };
        assert_eq!(
            render(&plan, &preview, true, false),
            concat!(
                r#"{"v":2,"type":"protected","path":{"text":"kept"},"reason":"keep_marker"}"#,
                "\n",
                r#"{"v":2,"type":"candidate","path":{"text":"a.o"},"bytes":18446744073709551615,"hint":"compiler object"}"#,
                "\n",
                r#"{"v":2,"type":"candidate","path":{"text":"b.o"},"bytes":1,"hint":"compiler object"}"#,
                "\n",
                r#"{"v":2,"type":"summary","candidates":2,"bytes":18446744073709551616,"compression_candidates":0,"protected":1}"#,
                "\n",
            )
        );
    }

    #[cfg(unix)]
    #[test]
    fn preview_orders_and_encodes_non_utf8_names_losslessly() {
        use std::os::unix::ffi::OsStrExt;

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

    #[cfg(unix)]
    #[test]
    fn invalid_utf8_is_preserved_without_filesystem_support() {
        use std::os::unix::ffi::OsStrExt;
        let name = OsStr::from_bytes(b"x\xff");
        assert_eq!(
            serde_json::to_string(&PathRecord::from(Path::new(name))).unwrap(),
            r#"{"unix_bytes":[120,255]}"#
        );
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
