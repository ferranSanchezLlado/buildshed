//! Ruby outputs: Jekyll and Bootsnap caches, and installed Bundler gems.
use super::{Context, Match, directory, file, layout, lower_hex, owner};
use std::{fs, path::Path};

pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let (parent, output) = (ctx.parent, ctx.output);
    match ctx.name {
        ".jekyll-cache"
            if owner(parent, ctx.scope, &["Gemfile"]).is_some()
                && file(parent, "_config.yml")
                && file(output, ".gitignore")
                && directory(output, "Jekyll/Cache/Jekyll--Cache") =>
        {
            Some(Match::build("bundle exec jekyll build"))
        }
        "compile-cache-iseq"
            if layout(parent, &["tmp", "cache", "bootsnap"]).is_some_and(|project| {
                file(project, "Gemfile.lock") && file(project, "config/boot.rb")
            }) && file(parent, "load-path-cache")
                && bootsnap_shard(output) =>
        {
            Some(Match::build(
                "restart the application to rebuild the Bootsnap cache",
            ))
        }
        "bundle"
            if layout(parent, &["vendor"]).is_some_and(|project| file(project, "Gemfile.lock"))
                && directory(output, "ruby") =>
        {
            Some(Match::cache(
                "bundle install with the project's bundle path",
            ))
        }
        _ => None,
    }
}

/// Checks for the two-level hexadecimal filenames used by Bootsnap shards.
fn bootsnap_shard(output: &Path) -> bool {
    let Ok(shards) = fs::read_dir(output) else {
        return false;
    };
    shards.flatten().any(|shard| {
        lower_hex(shard.file_name().as_encoded_bytes(), 2)
            && shard.file_type().is_ok_and(|kind| kind.is_dir())
            && fs::read_dir(shard.path()).is_ok_and(|entries| {
                entries.flatten().any(|entry| {
                    lower_hex(entry.file_name().as_encoded_bytes(), 14)
                        && entry.file_type().is_ok_and(|kind| kind.is_file())
                })
            })
    })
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
        assert_eq!(recognize(&ctx), None);
        fs::write(output.join(".gitignore"), "*\n").unwrap();
        assert_eq!(
            recognize(&ctx),
            Some(Match::build("bundle exec jekyll build"))
        );
        assert_eq!(
            super::super::recognize(&parent.join("_site"), parent).unwrap(),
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
        assert_eq!(super::super::recognize(&output, &parent).unwrap(), None);
        fs::write(parent.join("load-path-cache"), "").unwrap();
        fs::write(output.join("af/arbitrary.txt"), "").unwrap();
        fs::create_dir(output.join("af/0123456789abcd")).unwrap();
        assert_eq!(super::super::recognize(&output, &parent).unwrap(), None);
        fs::write(output.join("af/0123456789abce"), "").unwrap();
        assert_eq!(
            super::super::recognize(&output, &parent)
                .unwrap()
                .map(|found| found.rule),
            Some(Match::build(
                "restart the application to rebuild the Bootsnap cache"
            ))
        );
        let old_output = application_cache.join("compile-cache-iseq");
        fs::rename(&output, &old_output).unwrap();
        fs::write(application_cache.join("load-path-cache"), "").unwrap();
        assert_eq!(
            super::super::recognize(&old_output, &application_cache).unwrap(),
            None
        );
        assert_eq!(
            super::super::recognize(&parent, &application_cache).unwrap(),
            None
        );
        assert_eq!(
            super::super::recognize(&application_cache, &root.join("tmp")).unwrap(),
            None
        );
    }
}
