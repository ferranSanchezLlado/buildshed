//! Meson build directories under any name, by what their introspection records.
use crate::fs::{EntryMetadata, tree};
use crate::protection::Protection;
use crate::rules::{Context, Match, ancestors_in_scope, file, plain, read_json, read_text, remote};
use sha2::{Digest, Sha256};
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
    let json = read_json(&ctx.output.join(info), 256 * 1024)?;
    let recorded = |key| json.get("directories")?.get(key)?.as_str().map(Path::new);
    if recorded("build")? != plain(ctx.output) {
        return None;
    }
    let source = recorded("source")?;
    ancestors_in_scope(ctx.parent, ctx.scope)
        .any(|dir| plain(dir) == source && file(dir, "meson.build"))
        .then(|| Match::build(HINT))
}

/// Matches `subprojects/<directory>` that Meson unpacked for a `.wrap` file beside it.
///
/// Meson writes the hash of that file last, so whatever is newer was changed
/// since. A wrap that redirects into the directory cannot be read without it.
pub(in crate::rules) fn subproject(ctx: &Context<'_>) -> Option<Match> {
    let stamp = ".meson-subproject-wrap-hash.txt";
    let project = ctx.project(&["subprojects"])?;
    if !file(ctx.output, stamp) || !file(project, "meson.build") {
        return None;
    }
    let stamp = ctx.output.join(stamp);
    let hash = read_text(&stamp, 128)?;
    let mut unpacked = false;
    for entry in std::fs::read_dir(ctx.parent).ok()? {
        let path = entry.ok()?.path();
        if path.extension().is_none_or(|extension| extension != "wrap") {
            continue;
        }
        let wrap = read_text(&path, 64 * 1024)?;
        if wrap.contains("[wrap-redirect]") && wrap.contains(&format!("{}/", ctx.name)) {
            return None;
        }
        let downloaded = |line: &str| {
            line.split_once('=')
                .is_some_and(|(key, url)| key.trim() == "source_url" && remote(url.trim()))
        };
        unpacked |= wrap.contains("[wrap-file]")
            && wrap.lines().any(downloaded)
            && hash.trim_end() == format!("{:x}", Sha256::digest(&wrap));
    }
    if !unpacked {
        return None;
    }
    let written = EntryMetadata::read(&stamp).ok()?.modified;
    let unmodified = matches!(
        tree::tree_size(ctx.output, tree::TreeKind::Contents),
        Ok(tree::Measurement::Bytes(size)) if size.newest <= written
    );
    Some(
        Match::cache("meson subprojects download")
            .protected_if(!unmodified, Protection::ModifiedDependency),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn info(source: &Path, build: &Path) -> String {
        serde_json::json!({
            "meson_version": {"full": "1.0.1", "major": 1, "minor": 0, "patch": 1},
            "directories": {
                "source": plain(source),
                "build": plain(build),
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
        // As scanned: verbatim on Windows, unlike what Meson writes.
        let root = tmp.path().canonicalize().unwrap();
        let project = root.join("inih");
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
        let elsewhere = root.join("other");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("meson.build"), "").unwrap();
        fs::write(&json, info(&elsewhere, &output)).unwrap();
        assert!(configured(&context(&root)).is_none());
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

    #[test]
    fn a_subproject_goes_unless_changed_or_needed_by_another_wrap() {
        let tmp = tempdir().unwrap();
        let subprojects = tmp.path().join("subprojects");
        let output = subprojects.join("glib-2.90.0");
        fs::create_dir_all(&output).unwrap();
        fs::write(tmp.path().join("meson.build"), "").unwrap();
        let wrap = "[wrap-file]\ndirectory = glib-2.90.0\nsource_url = https://example.com/a\n";
        fs::write(subprojects.join("glib.wrap"), wrap).unwrap();
        fs::write(output.join("meson.build"), "").unwrap();
        let found = || {
            crate::rules::recognize(&output, tmp.path())
                .unwrap()
                .map(|found| found.rule.protection)
        };
        let stamp = output.join(".meson-subproject-wrap-hash.txt");
        fs::write(&stamp, "0".repeat(64)).unwrap();
        assert_eq!(found(), None);
        fs::write(&stamp, format!("{:x}\n", Sha256::digest(wrap))).unwrap();
        assert_eq!(found(), Some(None));
        let changed = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        let source = fs::File::create(output.join("glib.c")).unwrap();
        source.set_modified(changed).unwrap();
        assert_eq!(found(), Some(Some(Protection::ModifiedDependency)));
        fs::remove_file(output.join("glib.c")).unwrap();
        fs::write(&stamp, fs::read(&stamp).unwrap()).unwrap();
        assert_eq!(found(), Some(None));
        let redirect = "[wrap-redirect]\nfilename = glib-2.90.0/subprojects/pcre2.wrap\n";
        fs::write(subprojects.join("pcre2.wrap"), redirect).unwrap();
        assert_eq!(found(), None);
        fs::remove_file(subprojects.join("pcre2.wrap")).unwrap();
        for (url, matches) in [
            ("ftp://example.com/a", true),
            ("file:///home/me/a", false),
            ("/home/me/a", false),
        ] {
            let wrap = wrap.replace("https://example.com/a", url);
            fs::write(subprojects.join("glib.wrap"), &wrap).unwrap();
            fs::write(&stamp, format!("{:x}", Sha256::digest(&wrap))).unwrap();
            assert_eq!(found().is_some(), matches, "{url}");
        }
    }
}
