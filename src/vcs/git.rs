//! Git subprocess policy and low-level query helpers.
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Output, Stdio},
    sync::{Mutex, OnceLock, mpsc},
    thread,
    time::Duration,
};

/// How long a query may take. Git waits forever for whoever writes to a FIFO that has the
/// name of one of its files. Slower queries fail, so that what they are about stays.
const PATIENCE: Duration = Duration::from_secs(60);

/// Run a Git query in `root`, which must not change anything, with repository hooks,
/// fetches and inherited Git overrides disabled. Its messages are dropped.
pub(crate) fn git(root: &Path, args: &[&str], path: Option<&OsStr>) -> io::Result<Output> {
    let (status, stdout) = git_read(root, args, path, usize::MAX)?;
    // Never nothing instead of something that came too late.
    if stdout.is_none() && status.success() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let stdout = stdout.unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

/// Start a Git child while no other thread is starting one.
///
/// macOS has no `pipe2`, so std sets close-on-exec on new pipe ends only after
/// creating them. A concurrent spawn can inherit another command's pipe end in
/// that window; if the long-lived `check-ignore` process inherits it, a reader
/// of the other command never sees EOF.
pub(super) fn spawn(cmd: &mut Command) -> io::Result<Child> {
    static SPAWN: Mutex<()> = Mutex::new(());
    let _guard = super::lock(&SPAWN);
    let missing = cmd.get_program().is_empty();
    cmd.spawn().map_err(|error| match error.kind() {
        // Buildshed cannot verify Git state without Git; say so instead of a bare ENOENT.
        kind if missing || kind == io::ErrorKind::NotFound => io::Error::new(
            io::ErrorKind::NotFound,
            "git was not found on PATH; buildshed needs it to check Git repositories",
        ),
        _ => error,
    })
}

/// [`git`], keeping at most `limit` bytes of stdout. Git is killed if it writes more or
/// runs out of [`PATIENCE`], which yields `None` in place of stdout.
pub(crate) fn git_read(
    root: &Path,
    args: &[&str],
    path: Option<&OsStr>,
    limit: usize,
) -> io::Result<(ExitStatus, Option<Vec<u8>>)> {
    let mut command = git_command(root, args);
    command.args(path);
    query(command, String::new(), limit, PATIENCE)
}

/// [`git_read`], for Git to read `input`.
pub(super) fn git_fed(
    root: &Path,
    args: &[&str],
    input: String,
    limit: usize,
) -> io::Result<(ExitStatus, Option<Vec<u8>>)> {
    query(git_command(root, args), input, limit, PATIENCE)
}

fn query(
    mut command: Command,
    input: String,
    limit: usize,
    patience: Duration,
) -> io::Result<(ExitStatus, Option<Vec<u8>>)> {
    let stdin = if input.is_empty() {
        Stdio::null()
    } else {
        Stdio::piped()
    };
    let mut child = spawn(
        command
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let (sender, receiver) = mpsc::channel();
    let worker = thread::Builder::new().spawn(move || {
        // If Git stops reading, its status says so.
        let _ = stdin.map(|mut stdin| stdin.write_all(input.as_bytes()));
        let mut bytes = Vec::new();
        let limited = stdout
            .expect("piped stdout")
            .take((limit as u64).saturating_add(1));
        let read = { limited }.read_to_end(&mut bytes);
        let _ = sender.send(read.map(|_| (bytes.len() <= limit).then_some(bytes)));
    });
    let read = match worker {
        Ok(_) => receiver.recv_timeout(patience).unwrap_or(Ok(None)),
        Err(error) => Err(error),
    };
    if !matches!(read, Ok(Some(_))) {
        let _ = child.kill();
    }
    let status = child.wait()?;
    Ok((status, read?))
}

/// Check that a Git command succeeds and writes exactly `expected` to stdout.
pub(crate) fn git_outputs(root: &Path, args: &[&str], expected: &[u8]) -> crate::Result<bool> {
    let (status, stdout) = git_read(root, args, None, expected.len())?;
    Ok(status.success() && stdout.as_deref() == Some(expected))
}

/// Build a Git command with safe, deterministic environment defaults.
pub(super) fn git_command(root: &Path, args: &[&str]) -> Command {
    let mut cmd = bare_command(git_program());
    // Every `root` is a top level. Git must not fall back to a repository above it.
    if let Ok(above) = std::env::join_paths(root.parent()) {
        cmd.env("GIT_CEILING_DIRECTORIES", above);
    }
    // In a partial clone, Git fetches objects it cannot read, by a command that the
    // repository may name. Before 2.45 it only knows the second of these.
    cmd.env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "none");
    cmd.current_dir(root)
        .args([
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "-c",
            DISABLED_HOOKS_CONFIG,
        ])
        .args(args);
    cmd
}

/// Build a command for `program` without inherited Git overrides.
fn bare_command(program: &OsStr) -> Command {
    let mut cmd = Command::new(program);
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

/// The Git executable for every query, resolved once per process; empty if there is none.
fn git_program() -> &'static OsStr {
    static PROGRAM: OnceLock<OsString> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let git = git_on_path().unwrap_or_default();
        resolve_git(&git).unwrap_or(git)
    })
}

/// The first Git in `PATH`. Relative directories are left out: Git starts in the scanned
/// tree, where `node_modules/.bin` or `.` could hold any program of that name.
fn git_on_path() -> Option<OsString> {
    let name = format!("git{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|dir| executable(dir.join(&name)))
}

fn executable(git: PathBuf) -> Option<OsString> {
    (git.is_absolute() && git.is_file()).then(|| git.into_os_string())
}

/// On macOS `/usr/bin/git` is an `xcrun` shim that starts another process on
/// every call. Git reports the directory of its real executable as its exec
/// path; running that binary directly roughly halves the cost of each query.
/// Asking takes as long as several queries, so the usual answer comes first.
#[cfg(target_os = "macos")]
fn resolve_git(first: &OsStr) -> Option<OsString> {
    if let Some(program) = developer_git(first) {
        return Some(program);
    }
    let output = spawn(
        bare_command(first)
            .arg("--exec-path")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .ok()?
    .wait_with_output()
    .ok()?;
    if !output.status.success() {
        return None;
    }
    executable(git_path(output.stdout.strip_suffix(b"\n")?)?.join("git"))
}

/// The Git that the shim `/usr/bin/git` runs, where that is plain to see:
/// `xcrun` takes the developer directory from the environment, the
/// `xcode-select` link, Xcode, or the Command Line Tools, in that order.
#[cfg(target_os = "macos")]
fn developer_git(first: &OsStr) -> Option<OsString> {
    let set = |name| std::env::var_os(name).is_some();
    if first != "/usr/bin/git" || set("DEVELOPER_DIR") || set("TOOLCHAINS") {
        return None;
    }
    let dir = match fs::read_link("/var/db/xcode_select_link") {
        Ok(dir) => dir,
        Err(error) if error.kind() != io::ErrorKind::NotFound => return None,
        Err(_) if Path::new("/Applications/Xcode.app").exists() => return None,
        Err(_) => "/Library/Developer/CommandLineTools".into(),
    };
    executable(dir.join("usr/bin/git"))
}

#[cfg(not(target_os = "macos"))]
fn resolve_git(_: &OsStr) -> Option<OsString> {
    None
}

#[cfg(unix)]
const DISABLED_HOOKS_CONFIG: &str = "core.hooksPath=/dev/null";
#[cfg(windows)]
const DISABLED_HOOKS_CONFIG: &str = "core.hooksPath=NUL";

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

#[cfg(all(test, unix))]
#[test]
fn a_query_that_never_ends_is_killed() {
    let mut command = Command::new("sleep");
    command.arg("600");
    let patience = Duration::from_millis(50);
    let (status, output) = query(command, String::new(), 1, patience).unwrap();
    assert!(!status.success() && output.is_none());
}
