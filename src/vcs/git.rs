//! Git subprocess policy and low-level query helpers.
use std::{
    ffi::OsStr,
    path::Path,
    process::{Command, ExitStatus, Output, Stdio},
};

/// Run Git in `root` with repository hooks and inherited Git overrides disabled.
pub(crate) fn git(root: &Path, args: &[&str], path: Option<&OsStr>) -> std::io::Result<Output> {
    git_command(root, args).args(path).output()
}

/// Drain stdout without retaining it; report whether Git produced any bytes.
pub(crate) fn git_has_output(
    root: &Path,
    args: &[&str],
    path: Option<&OsStr>,
) -> std::io::Result<(ExitStatus, bool)> {
    let mut child = git_command(root, args)
        .args(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let bytes = std::io::copy(
        &mut child.stdout.take().expect("piped stdout"),
        &mut std::io::sink(),
    );
    if bytes.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    Ok((status, bytes? != 0))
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
pub(super) fn join_git(
    worker: std::thread::ScopedJoinHandle<'_, std::io::Result<Output>>,
) -> std::io::Result<Output> {
    worker
        .join()
        .map_err(|_| std::io::Error::other("Git query worker panicked"))?
}
