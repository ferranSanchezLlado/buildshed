//! `clean`: preview first, confirmation, deletion report and repeatability.

use crate::common::{ANY_AGE, bin, cargo_output, cargo_project, clean, ok, run_ok};
use std::{fs, io::Write, path::Path, process::Stdio};
use tempfile::tempdir;

#[test]
fn clean_without_yes_refuses_piped_confirmation() {
    let tmp = tempdir().unwrap();
    cargo_project(tmp.path());
    let mut child = bin()
        .arg("clean")
        .arg(tmp.path())
        .args(ANY_AGE)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The process may exit before reading; a broken pipe is fine.
    let _ = child.stdin.take().unwrap().write_all(b"y\n");
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("refusing to delete without confirmation; rerun with --yes"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(tmp.path().join("target/release/app").is_file());
}

#[test]
fn clean_with_yes_deletes_and_reports_total() {
    let tmp = tempdir().unwrap();
    cargo_output(tmp.path(), 1024);
    let out = clean(tmp.path());
    assert!(!tmp.path().join("target").exists());
    assert!(
        out.lines()
            .any(|l| l == "DELETED       1.0 KiB  \"target\""),
        "{out}"
    );
    assert_eq!(out.lines().last(), Some("Deleted 1 output (1.0 KiB)."));
}

#[test]
fn bare_invocation_previews_and_clean_previews_confirms_then_deletes() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let target = root.join("app/target");
    let protected = root.join("kept/target/release/app");
    let review = root.join(".DS_Store");
    cargo_project(&root.join("kept"));
    fs::write(root.join("kept/target/.buildshedkeep"), "").unwrap();
    fs::write(&review, "keep").unwrap();

    // Cover the explicit directory and the implicit current directory.
    for explicit_root in [true, false] {
        cargo_project(&root.join("app"));
        let invoke = |args: &[&str]| {
            let mut cmd = bin();
            cmd.current_dir(root).args(args);
            if explicit_root {
                cmd.arg(root);
            }
            cmd.arg("--older-than=0");
            cmd
        };
        let bare = ok(&mut invoke(&[]));
        assert_eq!(bare, ok(&mut invoke(&["scan"])));
        for label in ["CANDIDATE", "REVIEW", "\n1 protected (use -v to list)\n"] {
            assert!(bare.contains(label), "{bare}");
        }
        assert!(!bare.contains("PROTECTED"), "{bare}");
        let verbose = ok(&mut invoke(&["-v"]));
        assert!(
            verbose.contains("PROTECTED") && !verbose.contains("use -v"),
            "{verbose}"
        );
        assert!(target.is_dir());

        // Without a terminal there is nobody to ask, so clean refuses after the preview.
        let refused = invoke(&["clean"]).output().unwrap();
        assert!(!refused.status.success());
        assert!(
            String::from_utf8_lossy(&refused.stderr)
                .contains("refusing to delete without confirmation; rerun with --yes")
        );
        assert_eq!(String::from_utf8(refused.stdout).unwrap(), bare);
        assert!(target.is_dir());

        let clean = ok(&mut invoke(&["clean", "--yes"]));
        let deletions = clean.strip_prefix(&bare).expect(&clean);
        let lines: Vec<_> = deletions.lines().collect();
        assert_eq!(lines.len(), 2, "{clean}");
        assert!(
            lines[0].starts_with("DELETED ")
                && lines[0].contains(&format!("{:?}", Path::new("app").join("target"))),
            "{clean}"
        );
        assert!(lines[1].starts_with("Deleted 1 output ("), "{clean}");
        assert!(!target.exists());
        assert!(protected.is_file() && review.is_file());
    }
    let clean = ok(bin().arg("clean").arg(root));
    assert!(clean.ends_with("\nNothing to clean.\n"), "{clean}");
}

#[test]
fn clean_always_previews_before_deleting() {
    for flags in [
        &[][..],
        &["--verbose"],
        &["--large", "50MiB"],
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        &["--compress=3"],
    ] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        cargo_project(root);
        fs::write(root.join(".DS_Store"), "metadata").unwrap();
        let report = run_ok("clean", root, flags);
        assert!(
            report.contains("CANDIDATE") && report.contains("REVIEW"),
            "{flags:?}: {report}"
        );
        assert!(report.contains("Deleted 1 output"), "{report}");
        assert!(!root.join("target").exists() && root.join(".DS_Store").exists());
    }
}

#[test]
fn nested_project_scan_clean_is_permanent_and_repeatable() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("archive");
    let app = root.join("nested/app");
    cargo_project(&app);
    fs::create_dir(app.join("release")).unwrap();
    fs::write(app.join("release/custom"), "irreplaceable").unwrap();
    let report = run_ok("scan", &root, &["--large", "0"]);
    let custom_report_path = Path::new("nested")
        .join("app")
        .join("release")
        .join("custom");
    assert!(
        report.contains("1 candidate,") && report.contains(&format!("{custom_report_path:?}")),
        "{report}"
    );
    assert!(app.join("target/release/app").exists());
    clean(&root);
    assert!(!app.join("target").exists());
    assert!(app.join("release/custom").exists());
    clean(&root);
    assert!(!app.join("target").exists());
}
