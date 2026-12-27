//! Registration and safety regressions exercised against temporary Git repositories.

use super::*;
use crate::vcs::git;
use std::{ffi::OsStr, fs};

fn run(dir: &Path, args: &[&str], path: Option<&OsStr>) {
    let output = git(dir, args, path).unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Inspect `checkout` and return it only when its registration and contents are safe.
fn inspect(root: &Path, checkout: &Path) -> Result<Option<Candidate>> {
    let root = root.canonicalize()?;
    let checkout = checkout.canonicalize()?;
    let Some((owner, _)) = registration::linked_root(&checkout)? else {
        return Ok(None);
    };
    if !owner.starts_with(&root) || checkout == root {
        return Ok(None);
    }
    let Some(registration) = fresh_registration(&owner, &checkout)? else {
        return Ok(None);
    };
    let Some(candidate) = registration::inspect(&owner, &registration)? else {
        return Ok(None);
    };
    Ok(safety::is_safe(&candidate)?.then_some(candidate))
}

/// Revalidate `expected` and ask Git to remove the checkout without force.
fn remove(root: &Path, checkout: &Path, expected: &Candidate) -> Result<()> {
    let Some(registration) = fresh_registration(&expected.owner, &checkout.canonicalize()?)? else {
        return Err(format!("Git worktree is no longer registered: {checkout:?}").into());
    };
    let current = inspect_registered(
        &root.canonicalize()?,
        &expected.owner,
        &registration,
        crate::protection::Cutoff::new(std::time::Duration::ZERO),
    )?;
    if !matches!(current, Inspection::Eligible(ref measured) if &measured.candidate == expected) {
        return Err(
            format!("Git worktree changed or is no longer safe to remove: {checkout:?}").into(),
        );
    }
    git_remove(expected)
}

fn commit(dir: &Path, message: &str) {
    run(
        dir,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            message,
            "--allow-empty",
        ],
        None,
    );
}

fn setup(name: &OsStr) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let owner = root.path().join("main with spaces");
    let checkout = root.path().join(name);
    fs::create_dir(&owner).unwrap();
    run(&owner, &["init", "-q", "-b", "main", "--template="], None);
    fs::write(owner.join("tracked"), b"content\n").unwrap();
    fs::write(owner.join(".gitignore"), b"ignored\n").unwrap();
    run(&owner, &["add", "--", "tracked", ".gitignore"], None);
    commit(&owner, "initial");
    run(
        &owner,
        &["worktree", "add", "-qb", "topic", "--"],
        Some(checkout.as_os_str()),
    );
    (root, owner, checkout)
}

#[test]
fn removes_clean_worktree_and_keeps_branch() {
    #[cfg(target_os = "linux")]
    let name = {
        use std::os::unix::ffi::OsStrExt;
        OsStr::from_bytes(b"checkout \xff name")
    };
    #[cfg(not(target_os = "linux"))]
    let name = OsStr::new("checkout with spaces");
    let (root, owner, checkout) = setup(name);
    let candidate = inspect(root.path(), &checkout).unwrap().unwrap();
    assert_eq!(candidate.branch, "topic");
    remove(root.path(), &checkout, &candidate).unwrap();
    assert!(!checkout.exists());
    run(&owner, &["show-ref", "--verify", "refs/heads/topic"], None);
}

#[cfg(unix)]
#[test]
fn retains_checkout_with_newline_in_path() {
    let (root, owner, checkout) = setup(OsStr::new("checkout with\nnewline"));
    let (owner, checkout) = (
        owner.canonicalize().unwrap(),
        checkout.canonicalize().unwrap(),
    );
    // Git lists the checkout, but rev-parse cannot report its paths unambiguously.
    let registration = fresh_registration(&owner, &checkout).unwrap().unwrap();
    let root = root.path().canonicalize().unwrap();
    assert!(matches!(
        inspect_registered(
            &root,
            &owner,
            &registration,
            crate::protection::Cutoff::new(std::time::Duration::ZERO)
        )
        .unwrap(),
        Inspection::Retained
    ));
    assert!(inspect(&root, &checkout).unwrap().is_none());
    assert!(checkout.exists());
}

#[test]
fn revalidation_checks_ignored_content_and_hidden_index_entries() {
    let (root, _, checkout) = setup(OsStr::new("checkout"));
    let candidate = inspect(root.path(), &checkout).unwrap().unwrap();
    fs::write(checkout.join("ignored"), b"preserve").unwrap();
    assert!(remove(root.path(), &checkout, &candidate).is_err());
    fs::remove_file(checkout.join("ignored")).unwrap();

    for flag in ["assume-unchanged", "skip-worktree"] {
        let set = format!("--{flag}");
        let clear = format!("--no-{flag}");
        run(&checkout, &["update-index", &set, "--", "tracked"], None);
        assert!(inspect(root.path(), &checkout).unwrap().is_none());
        run(&checkout, &["update-index", &clear, "--", "tracked"], None);
    }
    assert_eq!(inspect(root.path(), &checkout).unwrap(), Some(candidate));
}

#[test]
fn rejects_a_pointer_to_another_registered_checkout() {
    let (root, owner, checkout) = setup(OsStr::new("checkout"));
    let other = root.path().join("other");
    run(
        &owner,
        &["worktree", "add", "-qf", "--"],
        Some(other.as_os_str()),
    );
    // Give both private administrative directories the same branch and HEAD.
    run(&other, &["symbolic-ref", "HEAD", "refs/heads/topic"], None);
    fs::copy(other.join(".git"), checkout.join(".git")).unwrap();
    assert!(inspect(root.path(), &checkout).unwrap().is_none());
}

#[test]
fn preserves_commits_only_reachable_from_private_reflog() {
    let (root, _, checkout) = setup(OsStr::new("checkout"));
    run(&checkout, &["checkout", "--detach"], None);
    commit(&checkout, "detached commit");
    run(&checkout, &["checkout", "topic"], None);
    assert!(inspect(root.path(), &checkout).unwrap().is_none());
}

#[test]
fn only_applicable_external_filters_block_removal() {
    let (root, owner, checkout) = setup(OsStr::new("checkout"));
    let command = "echo invoked > filter-invoked; cat";
    run(&owner, &["config", "filter.test.clean", command], None);
    run(&owner, &["config", "filter.test.process", command], None);
    assert!(inspect(root.path(), &checkout).unwrap().is_some());

    let info = owner.join(".git/info");
    fs::create_dir_all(&info).unwrap();
    fs::write(info.join("attributes"), b"tracked filter=test\n").unwrap();
    assert!(inspect(root.path(), &checkout).unwrap().is_none());
    fs::write(checkout.join("tracked"), b"edited!\n").unwrap();
    assert!(inspect(root.path(), &checkout).unwrap().is_none());
    assert!(!checkout.join("filter-invoked").exists());
}

#[test]
fn no_filter_runs_whatever_its_name_and_in_no_submodule() {
    let (root, owner, checkout) = setup(OsStr::new("checkout"));
    let invoked = root.path().join("invoked");
    let command = format!(
        "echo > '{}'; cat",
        invoked.display().to_string().replace('\\', "/")
    );
    // Git asks a filter about a file only if its size or time changed.
    let touch = |file: &Path| {
        let file = fs::File::options().append(true).open(file).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
    };
    let config = owner.join(".git/config");
    let ordinary = fs::read(&config).unwrap();
    let odd = format!("[filter \"\u{e9}\"]\n\tclean = \"{command}\"\n").into_bytes();
    // As Latin-1, which is not valid UTF-8.
    let latin = |text: Vec<u8>| [&text[..9], b"\xe9", &text[11..]].concat();
    fs::write(&config, [ordinary.clone(), latin(odd)].concat()).unwrap();
    fs::create_dir_all(owner.join(".git/info")).unwrap();
    let attributes = owner.join(".git/info/attributes");
    fs::write(&attributes, b"* filter=\xe9\n").unwrap();
    touch(&checkout.join("tracked"));
    assert!(inspect(root.path(), &checkout).unwrap().is_none());
    fs::remove_file(attributes).unwrap();
    fs::write(&config, ordinary).unwrap();

    let inner = checkout.join("inner");
    fs::create_dir(&inner).unwrap();
    run(&inner, &["init", "-q"], None);
    fs::write(inner.join("file"), "x").unwrap();
    fs::write(inner.join(".gitattributes"), "file filter=inner\n").unwrap();
    run(&inner, &["add", "."], None);
    commit(&inner, "inner");
    run(&inner, &["config", "filter.inner.clean", &command], None);
    run(&checkout, &["add", "inner"], None);
    commit(&checkout, "submodule");
    touch(&inner.join("file"));
    assert!(inspect(root.path(), &checkout).unwrap().is_none());
    assert!(!invoked.exists());
}

#[test]
fn rejects_external_common_directory() {
    let outside = tempfile::tempdir().unwrap();
    let root = outside.path().join("scan");
    let owner = root.join("main");
    let checkout = root.join("checkout");
    fs::create_dir_all(&owner).unwrap();
    let common = outside.path().join("administration");
    run(
        &owner,
        &[
            "init",
            "-q",
            "-b",
            "main",
            "--template=",
            "--separate-git-dir",
        ],
        Some(common.as_os_str()),
    );
    commit(&owner, "initial");
    run(
        &owner,
        &["worktree", "add", "-qb", "topic", "--"],
        Some(checkout.as_os_str()),
    );
    assert!(inspect(&root, &checkout).unwrap().is_none());
    assert!(common.join("worktrees/checkout").is_dir());
}

#[test]
fn preserves_private_config_and_sparse_setup() {
    let (root, owner, checkout) = setup(OsStr::new("checkout"));
    let candidate = inspect(root.path(), &checkout).unwrap().unwrap();
    run(
        &owner,
        &["config", "extensions.worktreeConfig", "true"],
        None,
    );
    run(
        &checkout,
        &["config", "--worktree", "buildshed.keep", "true"],
        None,
    );
    assert!(remove(root.path(), &checkout, &candidate).is_err());
    fs::remove_file(candidate.git_dir.join("config.worktree")).unwrap();

    let info = candidate.git_dir.join("info");
    fs::create_dir_all(&info).unwrap();
    fs::write(info.join("sparse-checkout"), b"/*\n").unwrap();
    assert!(inspect(root.path(), &checkout).unwrap().is_none());
    fs::remove_file(info.join("sparse-checkout")).unwrap();

    run(&owner, &["config", "core.sparseCheckout", "true"], None);
    assert!(inspect(root.path(), &checkout).unwrap().is_none());
}
