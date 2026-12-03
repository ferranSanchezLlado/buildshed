//! Recognizes Autoconf's generated cache directory.
use super::{Context, any, file};

/// Project input files used to identify Autoconf projects.
pub(super) const MANIFESTS: &[&str] = &["configure.ac", "configure.in"];

/// Matches an `autom4te.cache` directory containing Autoconf cache requests.
pub(super) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<super::Match>> {
    Ok((ctx.name == "autom4te.cache"
        && any(ctx.parent, &["configure.ac", "configure.in"])
        && file(ctx.output, "requests"))
    .then(|| super::Match::cache("autoreconf with the project's options")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn cache_requires_autoconf_input_and_cache_marker() {
        let root = tempdir().unwrap();
        let output = root.path().join("autom4te.cache");
        fs::create_dir(&output).unwrap();
        fs::write(output.join("requests"), "").unwrap();
        assert!(
            recognize(&Context {
                parent: root.path(),
                output: &output,
                name: "autom4te.cache",
                scope: root.path(),
            })
            .unwrap()
            .is_none()
        );
    }
}
