//! Git subprocess policy and low-level query helpers.
use std::{
    ffi::OsStr,
    fs, io,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Output, Stdio},
    sync::{Mutex, PoisonError},
};

/// Run Git in `root` with repository hooks and inherited Git overrides disabled.
pub(crate) fn git(root: &Path, args: &[&str], path: Option<&OsStr>) -> io::Result<Output> {
    let mut cmd = git_command(root, args);
    cmd.args(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    spawn(&mut cmd)?.wait_with_output()
}

/// Start a Git child while no other thread is starting one.
///
/// macOS has no `pipe2`, so std sets close-on-exec on new pipe ends only after
/// creating them. A concurrent spawn can inherit another command's pipe end in
/// that window; if the long-lived `check-ignore` process inherits it, a reader
/// of the other command never sees EOF.
pub(super) fn spawn(cmd: &mut Command) -> io::Result<Child> {
    static SPAWN: Mutex<()> = Mutex::new(());
    let _guard = SPAWN.lock().unwrap_or_else(PoisonError::into_inner);
    cmd.spawn()
}

/// Run Git with stdin and stderr closed, keeping at most `limit` bytes of stdout.
/// Git is killed if it writes more, which yields `None` in place of stdout.
pub(crate) fn git_read(
    root: &Path,
    args: &[&str],
    path: Option<&OsStr>,
    limit: usize,
) -> io::Result<(ExitStatus, Option<Vec<u8>>)> {
    let mut child = spawn(
        git_command(root, args)
            .args(path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )?;
    let mut stdout = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(limit as u64 + 1)
        .read_to_end(&mut stdout);
    let complete = read.is_ok() && stdout.len() <= limit;
    if !complete {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    Ok((status, complete.then_some(stdout)))
}

/// Check that a Git command succeeds and writes exactly `expected` to stdout.
pub(crate) fn git_outputs(root: &Path, args: &[&str], expected: &[u8]) -> crate::Result<bool> {
    let (status, stdout) = git_read(root, args, None, expected.len())?;
    Ok(status.success() && stdout.as_deref() == Some(expected))
}

/// Build a Git command with safe, deterministic environment defaults.
pub(super) fn git_command(root: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .args([
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "-c",
            DISABLED_HOOKS_CONFIG,
        ])
        .args(args);
    for (key, _) in std::env::vars_os() {
        if key
            .as_encoded_bytes()
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"GIT_"))
        {
            cmd.env_remove(key);
        }
    }
    cmd
}

#[cfg(unix)]
const DISABLED_HOOKS_CONFIG: &str = "core.hooksPath=/dev/null";
#[cfg(windows)]
const DISABLED_HOOKS_CONFIG: &str = "core.hooksPath=NUL";

/// Join a scoped Git query worker and convert a panic into an I/O error.
pub(super) fn join_git<T>(
    worker: std::thread::ScopedJoinHandle<'_, io::Result<T>>,
) -> io::Result<T> {
    worker
        .join()
        .map_err(|_| io::Error::other("Git query worker panicked"))?
}

/// Convert bytes to a canonical absolute path, rejecting invalid or missing paths.
pub(crate) fn canonical_absolute_path(bytes: &[u8]) -> Option<PathBuf> {
    let path = git_path(bytes)?;
    if !path.is_absolute() {
        return None;
    }
    path.canonicalize().ok()
}

/// Interpret Git path bytes using the platform's native path encoding.
pub(crate) fn git_path(bytes: &[u8]) -> Option<&Path> {
    #[cfg(unix)]
    {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        Some(Path::new(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(bytes).ok().map(Path::new)
    }
}

/// A non-directory `.git` marker may be a linked worktree, submodule, or
/// malformed repository. None is a safe place for independent cleanup.
pub(crate) fn opaque_checkout(path: &Path) -> io::Result<bool> {
    Ok(git_marker(path)?.is_some_and(|marker| !marker.is_dir()))
}

/// Return the file type of `path/.git` without following a symlink.
pub(crate) fn git_marker(path: &Path) -> io::Result<Option<fs::FileType>> {
    match path.join(".git").symlink_metadata() {
        Ok(metadata) => Ok(Some(metadata.file_type())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
