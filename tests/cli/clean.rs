//! `clean`: preview first, confirmation, deletion report and repeatability.

use crate::common::{bin, cargo_project, clean, ok, run_ok};
use std::{fs, io::Write, path::Path};
use tempfile::tempdir;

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

        // Without a terminal there is nobody to ask, so clean refuses after the
        // preview, whatever a pipe answers.
        let (answer, mut pipe) = std::io::pipe().unwrap();
        pipe.write_all(b"y\n").unwrap();
        drop(pipe);
        let refused = invoke(&["clean"]).stdin(answer).output().unwrap();
        assert!(!refused.status.success());
        assert!(
            String::from_utf8_lossy(&refused.stderr)
                .contains("refusing to change files without confirmation; rerun with --yes")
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
