//! Persistent, bounded Git ignore checks for paths within a worktree.
use super::{git::spawn, git_command};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

const MAX_PATH_BYTES: usize = 16 * 1024;
const MAX_RESPONSE_BYTES: u64 = 256 * 1024;
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Git can reuse ignore rules across requests. Only use this snapshot during discovery
/// or for one cleanup batch.
pub(super) struct IgnoreProcess {
    child: Child,
    requests: Sender<Vec<u8>>,
    replies: Receiver<Option<Option<bool>>>,
}

impl IgnoreProcess {
    /// Start Git's NUL-delimited verbose ignore-query protocol for `root`.
    pub(super) fn start(root: &Path) -> io::Result<Self> {
        let mut command = git_command(
            root,
            &[
                "check-ignore",
                "-z",
                "--verbose",
                "--non-matching",
                "--stdin",
            ],
        );
        command.env("GIT_FLUSH", "1");
        Self::spawn(command)
    }

    /// Start a query process and its response-reading worker.
    pub(super) fn spawn(mut command: Command) -> io::Result<Self> {
        let mut child = spawn(
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null()),
        )?;
        let mut input = child.stdin.take().expect("piped stdin");
        let mut output = BufReader::new(child.stdout.take().expect("piped stdout"));
        let (requests, incoming) = mpsc::channel::<Vec<u8>>();
        let (outgoing, replies) = mpsc::channel();
        // A stalled Git must not block discovery or prevent Drop from killing it.
        let worker = thread::Builder::new().spawn(move || {
            for path in incoming {
                let result = input
                    .write_all(&path)
                    .and_then(|()| input.write_all(b"\0"))
                    .and_then(|()| input.flush())
                    .ok()
                    .and_then(|()| read_response(&mut output, &path));
                if outgoing.send(result).is_err() || result.is_none() {
                    break;
                }
            }
        });
        if let Err(error) = worker {
            stop(&mut child);
            return Err(error);
        }
        Ok(Self {
            child,
            requests,
            replies,
        })
    }

    /// Query whether the pattern that decides about a relative path ignores it, if any
    /// matches; return `None` on protocol failure.
    pub(super) fn query(&mut self, relative: &[u8]) -> Option<Option<bool>> {
        if relative.len() > MAX_PATH_BYTES || relative.contains(&0) {
            return None;
        }
        let mut path = Vec::with_capacity(relative.len() + 2);
        path.extend_from_slice(b"./");
        path.extend_from_slice(relative);
        self.requests.send(path).ok()?;
        self.replies.recv_timeout(RESPONSE_TIMEOUT).ok()?
    }
}

impl Drop for IgnoreProcess {
    /// Stop the child process so it cannot outlive its owner.
    fn drop(&mut self) {
        stop(&mut self.child);
        // Dropping the request sender also releases the worker if it was idle.
    }
}

/// Kill and reap a child process, ignoring shutdown errors.
fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Parse one bounded verbose `check-ignore` response for the requested path.
fn read_response(output: &mut impl BufRead, path: &[u8]) -> Option<Option<bool>> {
    let mut output = output.take(MAX_RESPONSE_BYTES);
    let source = read_field(&mut output)?;
    let line = read_field(&mut output)?;
    let pattern = read_field(&mut output)?;
    if read_field(&mut output)? != path {
        return None;
    }
    if source.is_empty() && line.is_empty() && pattern.is_empty() {
        return Some(None);
    }
    if source.is_empty()
        || !line.iter().all(u8::is_ascii_digit)
        || !line.iter().any(|&byte| byte != b'0')
        || pattern.is_empty()
    {
        return None;
    }
    // Verbose output includes negations; an escaped leading `!` keeps its backslash.
    Some(Some(pattern[0] != b'!'))
}

/// Read one NUL-terminated field from the bounded response.
fn read_field(output: &mut impl BufRead) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    output.read_until(0, &mut bytes).ok()?;
    (bytes.pop() == Some(0)).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn git_reports_positive_negated_and_nonmatching_paths_individually() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(
            super::super::git(root, &["init"], None)
                .unwrap()
                .status
                .success()
        );
        fs::write(root.join(".gitignore"), "*.tmp\n!keep.tmp\n\\!literal\n").unwrap();
        let mut process = IgnoreProcess::start(root).unwrap();
        for (path, expected) in [
            ("absent", None),
            ("keep.tmp", Some(false)),
            ("drop.tmp", Some(true)),
            ("!literal", Some(true)),
        ] {
            assert_eq!(process.query(path.as_bytes()), Some(expected), "{path}");
        }
        #[cfg(unix)]
        assert_eq!(process.query(b"with\nnewline.tmp"), Some(Some(true)));
    }

    #[test]
    fn malformed_and_oversized_responses_fail() {
        let path = b"./target";
        for response in [
            b"\0\0\0./wrong\0".as_slice(),
            b"\0\0\0./target",
            b".gitignore\0x\0target\0./target\0",
        ] {
            assert_eq!(read_response(&mut &response[..], path), None);
        }
        let oversized = vec![b'x'; MAX_RESPONSE_BYTES as usize + 1];
        assert_eq!(read_response(&mut oversized.as_slice(), path), None);
    }
}
