//! Meson build directories under any name, by what their introspection records.
use crate::rules::{Context, Match, ancestors_in_scope, file};
use std::path::Path;

pub(crate) const HINT: &str = "meson setup and compile";

/// Matches any build directory whose `meson-info.json` records it and an
/// in-scope source tree above it.
///
/// `meson setup BUILDDIR` writes `meson-info/meson-info.json` with
/// `directories.source` and `directories.build` (`mesonbuild/mintro.py`).
/// Compare them with directories the scanner already reached; never follow a
/// recorded path.
pub(crate) fn configured(ctx: &Context<'_>) -> Option<Match> {
    let info = "meson-info/meson-info.json";
    if !file(ctx.output, info) || !file(ctx.output, "meson-private/coredata.dat") {
        return None;
    }
    let bytes = crate::fs::read_regular(&ctx.output.join(info), 256 * 1024)?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let recorded = |key| json.get("directories")?.get(key)?.as_str().map(Path::new);
    if recorded("build")? != ctx.output {
        return None;
    }
    let source = recorded("source")?;
    ancestors_in_scope(ctx.parent, ctx.scope)
        .any(|dir| dir == source && file(dir, "meson.build"))
        .then(|| Match::build(HINT))
}

#[cfg(test)]
mod tests {
    use super::configured;
    use crate::rules::Context;
    use std::{fs, path::Path};
    use tempfile::tempdir;

    fn info(source: &Path, build: &Path) -> String {
        serde_json::json!({
            "meson_version": {"full": "1.0.1", "major": 1, "minor": 0, "patch": 1},
            "directories": {
                "source": source,
                "build": build,
                "info": build.join("meson-info"),
            },
            "introspection": {"version": {"full": "1.0.0"}, "information": {}},
            "build_files_updated": true,
            "error": false,
        })
        .to_string()
    }

    #[test]
    fn custom_build_dir_records_itself_and_an_in_scope_source() {
        let tmp = tempdir().unwrap();
        let project = tmp.path().join("inih");
        let output = project.join("builddir");
        fs::create_dir_all(output.join("meson-info")).unwrap();
        fs::create_dir_all(output.join("meson-private")).unwrap();
        fs::write(project.join("meson.build"), "project('inih', 'c')").unwrap();
        fs::write(output.join("meson-private/coredata.dat"), "").unwrap();
        let json = output.join("meson-info/meson-info.json");
        fs::write(&json, info(&project, &output)).unwrap();
        let context = |scope| Context {
            parent: &project,
            output: &output,
            name: "builddir",
            scope,
        };
        assert!(configured(&context(&project)).is_some());
        assert!(configured(&context(&output)).is_none());

        // Near misses: a source elsewhere, another build dir, no source manifest.
        let elsewhere = tmp.path().join("other");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("meson.build"), "").unwrap();
        fs::write(&json, info(&elsewhere, &output)).unwrap();
        assert!(configured(&context(tmp.path())).is_none());
        fs::write(&json, info(&project, &project.join("build"))).unwrap();
        assert!(configured(&context(&project)).is_none());
        fs::write(&json, info(&project, &output)).unwrap();
        fs::remove_file(output.join("meson-private/coredata.dat")).unwrap();
        assert!(configured(&context(&project)).is_none());
        fs::write(output.join("meson-private/coredata.dat"), "").unwrap();
        fs::remove_file(project.join("meson.build")).unwrap();
        assert!(configured(&context(&project)).is_none());
        fs::write(&json, "not json").unwrap();
        fs::write(project.join("meson.build"), "").unwrap();
        assert!(configured(&context(&project)).is_none());
    }
}
