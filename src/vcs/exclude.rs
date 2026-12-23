//! Archives in the local `info/exclude` of a repository, which its linked worktrees share.

use super::{git, git_path, git_relative};
use crate::{
    Result,
    fs::{open_append, present},
};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Durably append a pattern for each of `archives`, in the worktree at `root`, that
/// matches nothing else.
pub(crate) fn exclude(root: &Path, archives: impl Iterator<Item = PathBuf>) -> Result<()> {
    let path = |name| -> Result<PathBuf> {
        let output = git(root, &["rev-parse", "--git-path", name], None)?;
        let file = output.stdout.strip_suffix(b"\n").and_then(git_path);
        Ok(root.join(file.ok_or("Git does not name the file")?))
    };
    // A `.git` file can name any repository. That of a linked worktree or of a submodule
    // also names its worktree, which was compared when the scan began.
    if !root.join(".git").is_dir()
        && !present(&path("gitdir")?)?
        && !git(root, &["config", "core.worktree"], None)?
            .status
            .success()
    {
        return Err("the repository does not name this worktree".into());
    }
    let file = path("info/exclude")?;
    let info = file.parent().unwrap_or(root);
    if !info.symlink_metadata()?.is_dir() {
        return Err(format!("{info:?} is a link").into());
    }
    // The last line may lack its end.
    let mut lines = vec![b'\n'];
    for archive in archives {
        lines.push(b'/');
        for &byte in git_relative(archive.strip_prefix(root)?).as_encoded_bytes() {
            if matches!(byte, b'\\' | b'*' | b'?' | b'[') {
                lines.push(b'\\');
            }
            lines.push(byte);
        }
        lines.push(b'\n');
    }
    let out = open_append(&file)?;
    let length = out.metadata()?.len();
    let written = (&out).write_all(&lines).and_then(|()| out.sync_all());
    // Half a line could match a whole directory.
    written.inspect_err(|_| _ = out.set_len(length))?;
    #[cfg(unix)]
    std::fs::File::open(info)?.sync_all()?;
    Ok(())
}
