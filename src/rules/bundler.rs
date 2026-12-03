//! Recognizes generated Ruby ecosystem outputs.
use super::{Context, Match, directory, file};
use std::{ffi::OsStr, fs, path::Path};

/// Ruby project marker used when protecting nested projects.
pub(super) const MANIFESTS: &[&str] = &["Gemfile"];

/// Matches known Jekyll, Bootsnap, and installed Bundler outputs.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    let (parent, output) = (ctx.parent, ctx.output);
    match ctx.name {
        ".jekyll-cache"
            if file(parent, "Gemfile")
                && file(parent, "_config.yml")
                && file(output, ".gitignore")
                && directory(output, "Jekyll/Cache/Jekyll--Cache") =>
        {
            return Ok(Some(Match::build("bundle exec jekyll build")));
        }
        "compile-cache-iseq"
            if parent.ends_with("tmp/cache/bootsnap")
                && parent.ancestors().nth(3).is_some_and(|project| {
                    file(project, "Gemfile.lock") && file(project, "config/boot.rb")
                })
                && file(parent, "load-path-cache")
                && bootsnap_shard(output) =>
        {
            return Ok(Some(Match::build(
                "restart the application to rebuild the Bootsnap cache",
            )));
        }
        _ => {}
    }

    let hint = match ctx.name {
        "bundle"
            if ctx.parent.file_name().and_then(|name| name.to_str()) == Some("vendor")
                && ctx
                    .parent
                    .parent()
                    .is_some_and(|parent| file(parent, "Gemfile.lock"))
                && directory(ctx.output, "ruby") =>
        {
            Some("bundle install with the project's bundle path")
        }
        _ => None,
    };
    Ok(hint.map(Match::cache))
}

/// Checks for the two-level hexadecimal filenames used by Bootsnap shards.
fn bootsnap_shard(output: &Path) -> bool {
    let Ok(shards) = fs::read_dir(output) else {
        return false;
    };
    shards.flatten().any(|shard| {
        hex_name(&shard.file_name(), 2)
            && shard.file_type().is_ok_and(|kind| kind.is_dir())
            && fs::read_dir(shard.path()).is_ok_and(|entries| {
                entries.flatten().any(|entry| {
                    hex_name(&entry.file_name(), 14)
                        && entry.file_type().is_ok_and(|kind| kind.is_file())
                })
            })
    })
}

/// Checks whether a filename is lowercase hexadecimal with the requested length.
fn hex_name(name: &OsStr, length: usize) -> bool {
    let bytes = name.as_encoded_bytes();
    bytes.len() == length
        && bytes
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jekyll_distinguishes_internal_cache_from_site_output() {
        let project = tempfile::tempdir().unwrap();
        let parent = project.path();
        let output = parent.join(".jekyll-cache");
        fs::create_dir_all(output.join("Jekyll/Cache/Jekyll--Cache")).unwrap();
        fs::write(parent.join("Gemfile"), "").unwrap();
        fs::write(parent.join("_config.yml"), "").unwrap();
        let ctx = Context {
            parent,
            output: &output,
            name: ".jekyll-cache",
            scope: parent,
        };
        assert_eq!(recognize(&ctx).unwrap(), None);
        fs::write(output.join(".gitignore"), "*\n").unwrap();
        assert_eq!(
            recognize(&ctx).unwrap(),
            Some(Match::build("bundle exec jekyll build"))
        );
        assert_eq!(
            super::super::recognize(parent, &parent.join("_site")).unwrap(),
            None
        );
    }

    #[test]
    fn bootsnap_keeps_the_rest_of_the_application_cache_out_of_scope() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let application_cache = root.join("tmp/cache");
        let parent = application_cache.join("bootsnap");
        let output = parent.join("compile-cache-iseq");
        fs::create_dir_all(output.join("af")).unwrap();
        fs::create_dir(root.join("config")).unwrap();
        fs::write(root.join("Gemfile.lock"), "").unwrap();
        fs::write(root.join("config/boot.rb"), "").unwrap();
        assert_eq!(super::super::recognize(&parent, &output).unwrap(), None);
        fs::write(parent.join("load-path-cache"), "").unwrap();
        fs::write(output.join("af/arbitrary.txt"), "").unwrap();
        fs::create_dir(output.join("af/0123456789abcd")).unwrap();
        assert_eq!(super::super::recognize(&parent, &output).unwrap(), None);
        fs::write(output.join("af/0123456789abce"), "").unwrap();
        assert_eq!(
            super::super::recognize(&parent, &output).unwrap(),
            Some(Match::build(
                "restart the application to rebuild the Bootsnap cache"
            ))
        );
        let old_output = application_cache.join("compile-cache-iseq");
        fs::rename(&output, &old_output).unwrap();
        fs::write(application_cache.join("load-path-cache"), "").unwrap();
        assert_eq!(
            super::super::recognize(&application_cache, &old_output).unwrap(),
            None
        );
        assert_eq!(
            super::super::recognize(&application_cache, &parent).unwrap(),
            None
        );
        assert_eq!(
            super::super::recognize(&root.join("tmp"), &application_cache).unwrap(),
            None
        );
    }
}
