//! C++ that Verilator generated from a hardware design, and what was compiled from it.
use crate::protection::Protection;
use crate::rules::{Context, Match, directory, holds, marker, read_text};
use std::path::Path;

/// Matches `obj_dir` while a source of the design that Verilator recorded is still
/// there. The project's test benches may write waveforms and coverage beside the code.
pub(in crate::rules) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let signature = "# DESCRIPTION: Verilator output: Timestamp data";
    if ctx.name != "obj_dir" || !marker(ctx.output, &format!("*__verFiles.dat={signature}")) {
        return None;
    }
    // `S <size and times> "<path from where Verilator ran>"`
    let source = |line: &str| {
        let path = line.strip_prefix("S ")?.split('"').nth(1)?;
        let own = !path.starts_with("obj_dir/") && Path::new(path).is_relative();
        Some(own && ctx.parent.join(path).is_file())
    };
    let designed = std::fs::read_dir(ctx.output).ok()?.flatten().any(|entry| {
        entry
            .file_name()
            .as_encoded_bytes()
            .ends_with(b"__verFiles.dat")
            && read_text(&entry.path(), 1024 * 1024)
                .is_some_and(|text| text.lines().any(|line| source(line) == Some(true)))
    });
    let result = |path: &Path| {
        let kind = path.extension().and_then(|kind| kind.to_str());
        matches!(kind, Some("vcd" | "fst" | "saif")) || path.ends_with("coverage.dat")
    };
    let results = directory(ctx.output, "logs") || holds(ctx.output, result, u8::MAX);
    designed.then(|| {
        Match::build("rerun Verilator, as the project's Makefile or script does")
            .protected_if(results, Protection::LocalData)
    })
}

#[test]
fn a_verilated_design_goes_while_its_source_is_there() {
    use crate::rules::tests::matched;
    use std::fs;
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join("sim/obj_dir");
    fs::create_dir_all(&output).unwrap();
    let record = output.join("Vtop__verFiles.dat");
    let text = "# DESCRIPTION: Verilator output: Timestamp data for --skip-identical.  Delete at will.\n\
        C \"--cc ../rtl/top.v\"\nS 1 2 3 4 5 0 \"../rtl/top.v\"\nT 1 2 3 4 5 0 \"obj_dir/Vtop.cpp\"\n";
    fs::write(&record, text).unwrap();
    let found = || matched(&output, root.path()).map(|rule| rule.protection);
    assert_eq!(found(), None);
    fs::create_dir(root.path().join("rtl")).unwrap();
    fs::write(root.path().join("rtl/top.v"), "").unwrap();
    assert_eq!(found(), Some(None));
    fs::create_dir_all(output.join("runs/unit/alu/seed/184")).unwrap();
    fs::write(output.join("runs/unit/alu/seed/184/trace.vcd"), "").unwrap();
    assert_eq!(found(), Some(Some(Protection::LocalData)));
    fs::remove_file(output.join("runs/unit/alu/seed/184/trace.vcd")).unwrap();
    fs::write(&record, text.replace("Verilator", "My")).unwrap();
    assert_eq!(found(), None);
}
