//! The commands that `restore` prints for the user to run. Their paths come from an
//! untrusted log or tree, so what cannot be quoted is only described.

use crate::{fs::present, rules::plain};
use std::{ffi::OsStr, path::Path};

/// How to use the log in `root`.
pub(crate) fn restore(root: &Path) -> String {
    match quoted(root) {
        Some(root) => format!("buildshed restore {root}"),
        None => format!("restore {root:?} by hand"),
    }
}

/// How to check out `branch` of `owner` at `path` again.
pub(crate) fn add_worktree(owner: &Path, path: &Path, branch: &str) -> String {
    match (quoted(owner), quoted(path), quoted(branch)) {
        (Some(owner), Some(path), Some(branch)) => {
            format!("git -C {owner} worktree add -- {path} {branch}")
        }
        _ => format!("add {path:?} by hand, from branch {branch:?} of {owner:?}"),
    }
}

/// How to connect the worktree at `path` with `owner` again.
pub(crate) fn repair_worktree(owner: &Path, path: &Path) -> String {
    match (quoted(owner), quoted(path)) {
        (Some(owner), Some(path)) => format!("git -C {owner} worktree repair {path}"),
        _ => format!("repair {path:?} of {owner:?} by hand"),
    }
}

/// The commands that install the versions in `list` as `output` again. `None` if a
/// path cannot be quoted, a lockfile would be overwritten, or for tox and nox, which
/// use only an environment that they made.
pub(crate) fn reinstall(
    output: &Path,
    list: &Path,
    made_with: Option<&str>,
) -> Option<Vec<String>> {
    let project = output.parent()?;
    let is_json = list.extension()? == "json";
    let is_conda = list.extension()? == "yml";
    let list = quoted(list)?;
    if is_conda {
        let output = quoted(output)?;
        return Some(vec![format!(
            "conda env create --prefix {output} --file {list}"
        )]);
    }
    if is_json {
        let lock = project.join("package-lock.json");
        // Not `npm ci`: npm's record lacks the optional packages of other platforms.
        return (!present(&lock).ok()?).then_some(vec![
            format!("cp {list} {}", quoted(&lock)?),
            format!(
                "npm --prefix {} install --package-lock=true",
                quoted(project)?
            ),
        ]);
    }
    if matches!(project.file_name()?.to_str()?, ".tox" | ".nox") {
        return None;
    }
    let version = made_with?.strip_prefix("Python ")?;
    let minor = version.split('.').take(2).collect::<Vec<_>>().join(".");
    let (python, installed) = if cfg!(windows) {
        (format!("py -{minor}"), r"Scripts\python.exe")
    } else {
        (format!("python{minor}"), "bin/python")
    };
    // PowerShell runs a quoted program only after `&`.
    let call = if cfg!(windows) { "& " } else { "" };
    let (output, installed) = (quoted(output)?, quoted(output.join(installed))?);
    Some(vec![
        format!("{python} -m venv {output}"),
        // The list is complete, and may hold what a resolver would refuse.
        format!("{call}{installed} -m pip install --no-deps -r {list}"),
    ])
}

/// `text` as one literal argument for the shell of this system: PowerShell on Windows.
/// Git refuses verbatim paths there.
fn quoted(text: impl AsRef<OsStr>) -> Option<String> {
    quote(plain(Path::new(&text)).to_str()?, cfg!(windows))
}

/// [`quoted`], unless `text` holds characters that change how a terminal shows the
/// rest. For PowerShell also none that it takes for an apostrophe, or a `"`, which old
/// versions pass on such that the program sees several arguments. Elsewhere no `\`: in
/// fish, an apostrophe after one does not end the argument.
fn quote(text: &str, powershell: bool) -> Option<String> {
    let hostile = |c: char| {
        c.is_control()
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            || powershell && matches!(c, '\u{2018}'..='\u{201b}' | '"')
            || !powershell && c == '\\'
    };
    let apostrophe = if powershell { "''" } else { r"'\''" };
    (!text.contains(hostile)).then(|| format!("'{}'", text.replace('\'', apostrophe)))
}

#[cfg(test)]
mod tests {
    use super::quote;

    #[cfg(windows)]
    #[test]
    fn git_gets_no_verbatim_path() {
        for (path, shown) in [
            (r"\\?\C:\a b", r"'C:\a b'"),
            (r"\\?\UNC\server\a", r"'\\?\UNC\server\a'"),
        ] {
            assert_eq!(super::quoted(path).as_deref(), Some(shown));
        }
    }

    #[test]
    fn a_quoted_argument_is_literal_or_refused() {
        // Combining marks and emoji selectors belong to the name.
        let marks = Some("'cafe\u{301} हि ❤\u{fe0f}'");
        for (text, sh, powershell) in [
            ("$(x)`y`", Some("'$(x)`y`'"), Some("'$(x)`y`'")),
            ("x\\'; id; '", None, Some("'x\\''; id; '''")),
            ("it's; rm", Some(r"'it'\''s; rm'"), Some("'it''s; rm'")),
            ("it’s; rm", Some("'it’s; rm'"), None),
            ("a\" \"b", Some("'a\" \"b'"), None),
            ("cafe\u{301} हि ❤\u{fe0f}", marks, marks),
            ("\u{1b}[2J", None, None),
            ("a\u{202e}b", None, None),
        ] {
            assert_eq!(quote(text, false).as_deref(), sh);
            assert_eq!(quote(text, true).as_deref(), powershell);
        }
    }
}
