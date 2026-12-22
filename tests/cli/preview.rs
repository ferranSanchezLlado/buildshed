//! Text preview: row format, sort order, summary lines and review-only paths.

use crate::common::{bin, cargo_output, node_output, ok, run_ok, scan_json, write};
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
fn sized_records_sort_by_bytes_then_path_in_text_and_json() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    for project in ["b", "a"] {
        cargo_output(&root.join(project), 12);
    }
    node_output(&root.join("web"), 2002);
    fs::write(root.join("review.bin"), vec![b'x'; 500]).unwrap();

    let rows = scan_json(root, &["--large", "500B"]);
    let sized: Vec<_> = rows
        .iter()
        .filter(|row| row["bytes"].is_number() && row["type"] != "summary")
        .map(|row| {
            (
                row["type"].as_str().unwrap(),
                PathBuf::from(row["path"]["text"].as_str().unwrap()),
            )
        })
        .collect();
    let a = Path::new("a").join("target");
    let b = Path::new("b").join("target");
    let web = Path::new("web").join("node_modules");
    assert_eq!(
        sized,
        [
            ("candidate", web),
            ("review", PathBuf::from("review.bin")),
            ("candidate", a.clone()),
            ("candidate", b),
        ]
    );
    let summary = rows.last().unwrap();
    assert_eq!(summary["candidates"], 3);
    assert_eq!(summary["protected"], 0);

    let text = run_ok("scan", root, &["--large", "500B"]);
    let labels: Vec<_> = text
        .lines()
        .map(|line| line.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(
        labels,
        ["CANDIDATE", "REVIEW", "CANDIDATE", "CANDIDATE", "3"],
        "{text}"
    );
    assert!(
        text.lines()
            .nth(1)
            .unwrap()
            .starts_with("REVIEW          500 B  ")
    );
    assert!(text.lines().nth(2).unwrap().contains(&format!("{a:?}")));
}

#[test]
fn protected_count_is_summarised_without_verbose() {
    let tmp = tempdir().unwrap();
    cargo_output(&tmp.path().join("app"), 1024);
    node_output(&tmp.path().join("web"), 512);
    write(&tmp.path().join("sdk/.buildshedkeep"), "");
    // The default cutoff keeps both fresh outputs; the summary says how to include them.
    assert_eq!(
        ok(bin().arg("scan").arg(tmp.path())),
        "0 candidates, 0 B\n\
         2 modified within 7d (use --older-than 0 to include)\n\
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
        let out = ok(bin().arg("scan").arg(tmp.path()).args(flags));
        assert!(!out.contains("REVIEW"), "{flags:?}:\n{out}");
    }
}

#[test]
fn closed_stdout_ends_quietly() {
    use std::process::Stdio;
    let tmp = tempdir().unwrap();
    for i in 0..200 {
        cargo_output(&tmp.path().join(format!("p{i}")), 1024);
    }
    let mut child = bin()
        .args(["scan", "--older-than", "0"])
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
