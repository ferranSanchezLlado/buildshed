//! Text preview: row format, sort order, summary lines and review-only paths.

use crate::common::{
    bin, cargo_output, git, linked, node_output, ok, repo, run_ok, scan_json, write,
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

#[test]
fn candidates_print_largest_first_with_iec_sizes_and_rebuild_hints() {
    let tmp = tempdir().unwrap();
    node_output(&tmp.path().join("a-web"), 512);
    cargo_output(&tmp.path().join("z-app"), 1024);
    assert_eq!(
        // Text output quotes native paths, so Windows prints backslashes.
        run_ok("scan", tmp.path(), &[]).replace("\\\\", "/"),
        "CANDIDATE     1.0 KiB  \"z-app/target\"  [cargo build [--release]]\n\
         CANDIDATE       512 B  \"a-web/node_modules\"  [npm ci]\n\
         2 candidates, 1.5 KiB\n"
    );
}

#[test]
fn protected_count_is_summarised_without_verbose() {
    let tmp = tempdir().unwrap();
    cargo_output(&tmp.path().join("app"), 1024);
    node_output(&tmp.path().join("web"), 512);
    write(&tmp.path().join("sdk/.buildshedkeep"), "");
    // The default cutoff keeps both fresh outputs; the summary says how to include them.
    assert_eq!(
        ok(bin().arg(tmp.path())),
        "0 candidates, 0 B\n\
         2 modified within 7d, 1.5 KiB of outputs (use --older-than 0 to include)\n\
         1 protected (use -v to list)\n"
    );
}

#[test]
fn large_file_threshold_is_inclusive_and_review_only() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let exact = root.join("exact.bin");
    let below = root.join("below.bin");
    fs::write(&exact, vec![b'x'; 1024 * 1024]).unwrap();
    fs::write(&below, vec![b'x'; 1024 * 1024 - 1]).unwrap();

    let report = run_ok("scan", root, &["--large", "1MiB"]);
    assert!(report.contains("REVIEW") && report.contains("exact.bin"));
    assert!(!report.contains("below.bin"));
    assert!(report.contains("0 candidates"));
    run_ok("clean", root, &["--large", "1MiB"]);
    assert!(exact.exists() && below.exists());
}

#[test]
fn small_cache_markers_and_project_reports_are_review_only() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let reports = [
        "rust/session.profraw",
        "python/.coverage",
        "dotnet/build.binlog",
        "TestResults/run.trx",
        "web/cache.tsbuildinfo",
        "php/.phpunit.result.cache",
        "pester/TestResults.xml",
        ".ipynb_checkpoints/notes-checkpoint.ipynb",
        "other/CACHEDIR.TAG",
        "other/.DS_Store",
        "other/Thumbs.db",
    ];
    // The same names without the project marker that makes them reports.
    let unrelated = [
        "other/session.profraw",
        "other/coverage.xml",
        "other/notes-checkpoint.ipynb",
        "other/TestResults.xml",
    ];
    for path in reports.iter().chain(&unrelated).chain(&[
        "rust/Cargo.toml",
        "python/pyproject.toml",
        "dotnet/App.csproj",
        "web/tsconfig.json",
        "php/composer.json",
        "pester/Example.Tests.ps1",
    ]) {
        write(&root.join(path), "preserve");
    }
    fs::write(
        root.join("other/CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )
    .unwrap();
    let report = run_ok("clean", root, &["--verbose"]);
    let listed = |path: &str| {
        report.contains(&format!(
            "{:?}",
            Path::new(path).components().collect::<PathBuf>()
        ))
    };
    for path in reports {
        assert!(listed(path), "{path} missing:\n{report}");
        assert!(root.join(path).exists());
    }
    for path in unrelated {
        assert!(!listed(path), "{path} listed:\n{report}");
        assert!(root.join(path).exists());
    }
    assert!(report.contains("Nothing to clean."));
}

#[test]
fn active_and_unselected_outputs_are_not_reviewed_inside() {
    let tmp = tempdir().unwrap();
    cargo_output(tmp.path(), 4096);
    // Without `--older-than`, the fresh output is active.
    for flags in [
        &["--large", "1KiB"][..],
        &["--large", "1KiB", "--only", "node", "--older-than", "0"],
    ] {
        let out = ok(bin().arg(tmp.path()).args(flags));
        assert!(!out.contains("REVIEW"), "{flags:?}:\n{out}");
    }
}

/// `(path, bytes)` of the rows of this type with this reason, by path.
fn rows(root: &Path, kind: &str, reason: &str) -> Vec<(String, Option<u64>)> {
    let mut found: Vec<_> = scan_json(root, &["--large", "4KiB"])
        .iter()
        .filter(|row| row["type"] == kind && row["reason"] == reason)
        .map(|row| {
            let path = row["path"]["text"].as_str().unwrap().replace('\\', "/");
            (path, row["bytes"].as_u64())
        })
        .collect();
    found.sort();
    found
}

#[test]
fn a_large_ignored_directory_that_no_rule_knows_is_reviewed_but_stays() {
    let tmp = tempdir().unwrap();
    let app = tmp.path().join("app");
    repo(&app);
    write(
        &app.join(".gitignore"),
        "target/\n/data/\n/small/\n/forced/\n/marked/\n/trees/\n",
    );
    let fill = |dir: &str| {
        for i in 0..5 {
            write(&app.join(dir).join(format!("deep/{i}")), [0; 1024]);
        }
    };
    for dir in ["data", "source", "forced", "marked"] {
        fill(dir);
    }
    write(&app.join("small/file"), [0; 4095]);
    write(&app.join("marked/.buildshedkeep"), "");
    git(&app, &["add", "-f", "forced/deep/1"]);
    // Both have a row of their own.
    write(&app.join("data/large"), [0; 4096]);
    cargo_output(&app.join("data/tool"), 8192);
    // Nothing says that a directory outside a repository is not source.
    write(&tmp.path().join("outside/file"), [0; 4095]);
    write(&tmp.path().join("outside/other"), [0; 4095]);

    let manifest = fs::metadata(app.join("data/tool/Cargo.toml")).unwrap();
    let data = ("app/data".to_owned(), Some(5 * 1024 + manifest.len()));
    let unrecognized = || rows(tmp.path(), "review", "unrecognized");
    assert_eq!(unrecognized(), std::slice::from_ref(&data));

    // The worktree has a row of its own; what it ignores is only covered there.
    linked(&app, &app.join("trees/topic"), "topic");
    write(&app.join("trees/topic/.gitignore"), "/cache/\n");
    fill("trees/topic/cache");
    fill("trees/topic/source");
    let cache = ("app/trees/topic/cache".to_owned(), Some(5 * 1024));
    assert_eq!(unrecognized(), [data, cache]);

    run_ok("clean", tmp.path(), &["--large", "4KiB"]);
    assert!(app.join("data/deep/0").exists() && !app.join("data/tool/target").exists());
}

#[test]
fn a_large_protected_output_is_listed_with_its_size() {
    let tmp = tempdir().unwrap();
    for name in ["nested", "marked"] {
        cargo_output(&tmp.path().join(name), 8192);
    }
    write(&tmp.path().join("nested/target/other/Cargo.toml"), "");
    write(&tmp.path().join("marked/target/.buildshedkeep"), "");
    let protected = |reason| rows(tmp.path(), "protected", reason);
    assert_eq!(
        protected("project_manifest"),
        [("nested/target".to_owned(), Some(8192))]
    );
    // The user knows it.
    assert_eq!(
        protected("keep_marker"),
        [("marked/target".to_owned(), None)]
    );
    assert_eq!(
        run_ok("scan", tmp.path(), &["--large", "4KiB"]).replace("\\\\", "/"),
        "PROTECTED     8.0 KiB  \"nested/target\"  [contains a project manifest]\n\
         0 candidates, 0 B\n\
         1 more protected (use -v to list)\n"
    );
}

#[test]
fn closed_stdout_ends_quietly() {
    use std::process::Stdio;
    let tmp = tempdir().unwrap();
    for i in 0..200 {
        cargo_output(&tmp.path().join(format!("p{i}")), 1024);
    }
    let mut child = bin()
        .args(["--older-than", "0"])
        .arg(tmp.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take()); // like `buildshed | head -0`
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
