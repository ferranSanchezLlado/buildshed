//! Why a path stays: the [`Protection`] reasons shown in previews and cleanup
//! errors, and the keep-marker, metadata, and age checks that find them.

use crate::{
    Result,
    fs::{EntryKind, list::Entry, present},
    vcs::OTHER_VCS,
};
use std::{
    ffi::OsStr,
    fmt, io,
    path::Path,
    time::{Duration, SystemTime},
};

/// Marker name that protects a directory and its descendants from cleanup.
pub(crate) const KEEP_MARKER: &str = ".buildshedkeep";

/// The `--older-than` boundary: anything modified at or after it is recent.
///
/// A zero age disables the check entirely, so even files with future
/// timestamps (clock skew, extracted archives) can be cleaned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cutoff(Option<SystemTime>);

impl Cutoff {
    /// The boundary `age` before now.
    pub(crate) fn new(age: Duration) -> Self {
        Self((!age.is_zero()).then(|| {
            SystemTime::now()
                .checked_sub(age)
                .unwrap_or(SystemTime::UNIX_EPOCH)
        }))
    }

    /// Whether `modified` falls inside the protected window.
    pub(crate) fn is_recent(self, modified: SystemTime) -> bool {
        self.0.is_some_and(|cutoff| modified >= cutoff)
    }
}

/// An output whose newest modification is recent stays.
pub(crate) fn staleness(newest: SystemTime, cutoff: Cutoff) -> Option<Protection> {
    cutoff
        .is_recent(newest)
        .then_some(Protection::RecentlyModified)
}

/// Reports whether `path` or any ancestor contains the keep marker.
pub(crate) fn kept_by_ancestor(path: &Path) -> io::Result<bool> {
    for ancestor in path.ancestors() {
        if holds_keep_marker(ancestor)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Compares names like the walk does, ignoring case on every filesystem. A
/// directory that cannot be listed may still answer for the exact name.
fn holds_keep_marker(dir: &Path) -> io::Result<bool> {
    let listed = || {
        // One lookup finds every spelling, much faster than a listing.
        #[cfg(target_os = "macos")]
        if ignores_case(dir) {
            return present(&dir.join(KEEP_MARKER));
        }
        for entry in std::fs::read_dir(dir)? {
            if entry?.file_name().eq_ignore_ascii_case(KEEP_MARKER) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    listed().or_else(|_: io::Error| present(&dir.join(KEEP_MARKER)))
}

/// Whether lookups in `dir` are known to ignore case.
#[cfg(target_os = "macos")]
fn ignores_case(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|dir| {
        // SAFETY: the path is NUL-terminated and outlives the call.
        unsafe { libc::pathconf(dir.as_ptr(), libc::_PC_CASE_SENSITIVE) == 0 }
    })
}

/// Returns whether a name identifies version-control administrative metadata.
pub(crate) fn metadata_name(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case(".git")
        || OTHER_VCS
            .iter()
            .any(|marker| name.eq_ignore_ascii_case(marker))
}

/// Reports whether `dir` contains Git administrative data.
pub(crate) fn administrative_dir(dir: &Path) -> io::Result<bool> {
    Ok(present(&dir.join("HEAD"))?
        && present(&dir.join("objects"))?
        && (present(&dir.join("refs"))? || present(&dir.join("reftable"))?))
}

/// [`administrative_dir`] for a directory already listed as `entries`. Names
/// rule out almost every directory; the filesystem decides the rest, because
/// only it knows how names compare.
pub(crate) fn holds_git_data(dir: &Path, entries: &[Entry]) -> io::Result<bool> {
    let listed = |name: &str| {
        entries
            .iter()
            .any(|entry| entry.name.eq_ignore_ascii_case(name))
    };
    Ok(listed("HEAD") && listed("objects") && administrative_dir(dir)?)
}

/// Directory extensions of macOS and iOS bundles: applications, frameworks,
/// and the loadable bundles Apple documents (plug-ins, app and system
/// extensions, XPC services, kernel and DriverKit extensions, Quick Look,
/// Spotlight, preference-pane, screen-saver, and Audio Unit bundles).
const BUNDLE_EXTENSIONS: &[&str] = &[
    "app",
    "framework",
    "bundle",
    "plugin",
    "appex",
    "xpc",
    "kext",
    "dext",
    "systemextension",
    "qlgenerator",
    "mdimporter",
    "prefPane",
    "saver",
    "component",
];

/// Whether the directory `dir` is an application or loadable bundle: a bundle
/// extension and an `Info.plist`, in `Contents/` (macOS) or at its root (iOS).
///
/// Bundles are sealed by their code signature, so buildshed treats them as opaque
/// on every platform: nothing inside is cleaned, reviewed, or compressed.
pub(crate) fn application_bundle(dir: &Path) -> bool {
    dir.extension().is_some_and(|extension| {
        BUNDLE_EXTENSIONS
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    }) && (crate::rules::file(dir, "Contents/Info.plist") || crate::rules::file(dir, "Info.plist"))
}

/// Rejects scan roots located inside repository metadata, or in an application bundle.
pub(crate) fn check_scan_root(root: &Path) -> Result<()> {
    for ancestor in root.ancestors() {
        if application_bundle(ancestor) {
            return Err(format!("refusing to scan an application bundle: {ancestor:?}").into());
        }
        if ancestor.file_name().is_some_and(metadata_name)
            || (ancestor != root && administrative_dir(ancestor)?)
        {
            return Err(
                format!("refusing to scan inside repository metadata: {ancestor:?}").into(),
            );
        }
    }
    Ok(())
}

/// Whether a build output, listed as `entries`, has at its top what looks like the
/// user's own: a document, or the database of a program that was run there. Tools
/// hardly write either in that place; projects that do are rarer than such files.
/// A website, with its `index.html`, has copies of the documents that the project publishes.
pub(crate) fn holds_own_file(entries: &[Entry]) -> bool {
    const DOCUMENTS: &[&str] = &[
        "txt", "md", "pdf", "rtf", "doc", "docx", "odt", "pages", "xls", "xlsx", "ods", "csv",
        "numbers", "ppt", "pptx", "odp", "ipynb",
    ];
    const DATABASES: &[&str] = &["kdbx", "db", "sqlite", "sqlite3", "duckdb"];
    // Parts of the names that tools do write there.
    const GENERATED: &[&str] = &[
        "CMake",             // CMake, OpenCV
        "install_manifest",  // CMake, ament
        "zephyr_",           // Zephyr
        "sysbuild_",         // Zephyr
        "junit-platform-",   // Maven's JUnit provider
        "maven-",            // Maven's Javadoc plugin
        ".build_artifacts.", // GraalVM
        "-status.txt",       // Bazel
        "warn-",             // PyInstaller
        "stack.sqlite3",     // Stack
        "build.db",          // SwiftPM, Xcode
        "manifest.db",       // SwiftPM
        ".VC.db",            // Visual Studio
    ];
    let website = entries.iter().any(|entry| entry.name == "index.html");
    let own = |Entry { name, metadata }: &Entry| {
        let extension = Path::new(name).extension().unwrap_or_default();
        let is_one = |kinds: &[&str]| {
            kinds
                .iter()
                .any(|kind| extension.eq_ignore_ascii_case(kind))
        };
        (is_one(DATABASES) || !website && is_one(DOCUMENTS))
            && matches!(metadata, Ok(found) if matches!(found.kind, EntryKind::File(_)))
            && !name
                .to_str()
                .is_some_and(|name| GENERATED.iter().any(|part| name.contains(part)))
    };
    entries.iter().any(own)
}

/// A check succeeded and found a reason to keep the candidate. A check that
/// couldn't run still returns an error through its normal `Result` path.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Protection {
    KeepMarker,
    WorkingDirectory,
    TrackedFiles,
    NotIgnored,
    NonGitRepository,
    GitAdministrativeDirectory,
    NotDirectory,
    VersionControlMetadata,
    ProjectManifest,
    ModifiedDependency,
    FilesystemBoundary,
    InvalidWorktreePointer,
    SpecialEntry,
    UnexpectedEntry,
    OwnFile,
    RecentlyModified,
    ApplicationBundle,
    Unreadable,
    SeparateCheckout,
    ChangedWorktree,
    LockedOrDetached,
    Virtualenv,
    ReleaseBuild,
    SavedSettings,
    LocalData,
    OpenInEditor,
    MissingSource,
    GlobalInstall,
    InstalledPackage,
    // Why a file or directory is only listed for review.
    LargeFile,
    /// The only one for a directory.
    Unrecognized,
    LooksGenerated,
    InterruptedRun,
    ExcludedFromCleanup,
    AlreadyArchived,
    ArchiveNameUnavailable,
    ArchiveNotIgnored,
    UnsupportedMetadata,
    LinkTarget,
}

impl fmt::Display for Protection {
    /// Render the reason shown in preview brackets and cleanup errors.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::KeepMarker => "keep marker",
            Self::WorkingDirectory => "contains the current working directory",
            Self::TrackedFiles => "tracked by Git",
            Self::NotIgnored => "not ignored by Git",
            Self::NonGitRepository => "inside a non-Git version control repository",
            Self::GitAdministrativeDirectory => "contains a Git administrative directory",
            Self::NotDirectory => "candidate is not a directory",
            Self::VersionControlMetadata => "contains version control metadata",
            Self::ProjectManifest => "contains a project manifest",
            Self::ModifiedDependency => "contains a dependency changed since its download",
            Self::FilesystemBoundary => "crosses a mount or filesystem boundary",
            Self::InvalidWorktreePointer => "worktree .git is not a regular file",
            Self::SpecialEntry => "contains a special filesystem entry",
            Self::UnexpectedEntry => "contains an entry its tool does not create",
            Self::OwnFile => {
                "has a file at its top that looks like your own, such as notes or a database"
            }
            Self::RecentlyModified => "modified within --older-than",
            Self::ApplicationBundle => "application bundle",
            Self::Unreadable => "unreadable",
            Self::SeparateCheckout => "separate Git checkout; scan it directly",
            Self::ChangedWorktree => {
                "linked worktree with uncommitted changes or other local state"
            }
            Self::LockedOrDetached => "locked or detached linked worktree",
            Self::Virtualenv => {
                "virtualenv or Conda environment without a known way to recreate it"
            }
            Self::ReleaseBuild => "holds a release or its debug symbols",
            Self::SavedSettings => "may hold settings that you saved in it",
            Self::LocalData => "holds data that a rebuild does not bring back",
            Self::OpenInEditor => "its project is open in an editor",
            Self::MissingSource => "holds bytecode without its source file",
            Self::GlobalInstall => "globally installed tools, not a project",
            Self::InstalledPackage => "installed packages, not build output",
            Self::LargeFile => "large file",
            Self::Unrecognized => "ignored by Git, not a known output",
            Self::LooksGenerated => "looks generated",
            Self::InterruptedRun => "left by an interrupted run",
            Self::ExcludedFromCleanup => "excluded from cleanup",
            Self::AlreadyArchived => "already an archive",
            Self::ArchiveNameUnavailable => "its .zst name is taken or invalid",
            Self::ArchiveNotIgnored => "its .zst would not be ignored by Git",
            Self::UnsupportedMetadata => "unsupported links, permissions or attributes",
            Self::LinkTarget => "a symbolic link points to it",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundles_need_an_extension_and_an_info_plist() {
        let temp = tempfile::tempdir().unwrap();
        let bundle = |name: &str, plist: &str| {
            let dir = temp.path().join(name);
            std::fs::create_dir_all(dir.join(plist).parent().unwrap()).unwrap();
            std::fs::write(dir.join(plist), "").unwrap();
            dir
        };
        assert!(application_bundle(&bundle(
            "Foo.app",
            "Contents/Info.plist"
        )));
        assert!(application_bundle(&bundle("Ios.app", "Info.plist")));
        assert!(application_bundle(&bundle(
            "Pane.prefpane",
            "Contents/Info.plist"
        )));
        assert!(!application_bundle(&bundle("plain", "Contents/Info.plist")));
        assert!(!application_bundle(&bundle(
            "Bare.app",
            "Contents/Other.plist"
        )));
        let dir = bundle("Dir.framework", "Info.plist/nested");
        assert!(!application_bundle(&dir));
        #[cfg(unix)]
        {
            let linked = temp.path().join("Linked.app");
            std::fs::create_dir(&linked).unwrap();
            std::os::unix::fs::symlink(dir.join("Info.plist/nested"), linked.join("Info.plist"))
                .unwrap();
            assert!(!application_bundle(&linked));
        }
    }

    #[test]
    fn zero_age_disables_the_cutoff_even_for_future_times() {
        let future = SystemTime::now() + Duration::from_secs(3600);
        assert!(!Cutoff::new(Duration::ZERO).is_recent(future));
        assert!(Cutoff::new(Duration::from_secs(60)).is_recent(future));
        assert!(!Cutoff::new(Duration::from_secs(60)).is_recent(SystemTime::UNIX_EPOCH));
    }
}
