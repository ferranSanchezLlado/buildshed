//! Fixed on-disk signatures: an output name, a manifest beside it, and markers inside it.
use super::{Context, Match, all, any, hex};

/// A fixed signature: the output name, any one manifest beside it, and every
/// [`marker`](super::marker) inside it. A leading `*` in `output` matches a
/// name suffix; in `DIR/NAME` the manifest is beside `DIR`.
pub(super) struct Entry {
    pub(super) output: &'static str,
    pub(super) manifests: &'static [&'static str],
    pub(super) markers: &'static [&'static str],
    pub(super) hint: &'static str,
    /// [`Match::build`] or [`Match::cache`].
    pub(super) kind: fn(&'static str) -> Match,
}

impl Entry {
    pub(super) fn recognize(&self, ctx: &Context<'_>) -> Option<Match> {
        let (project, output) = match self.output.split_once('/') {
            Some((dir, name)) => (ctx.project(&[dir])?, name),
            None => (ctx.parent, self.output),
        };
        let named = match output.strip_prefix('*') {
            Some(suffix) => ctx.name.ends_with(suffix),
            None => ctx.name == output,
        };
        (named && any(project, self.manifests) && all(ctx.output, self.markers))
            .then(|| (self.kind)(self.hint))
    }
}

/// Matches fpm's `build/<compiler>_<hash>`, never the Git checkouts in
/// `build/dependencies`.
pub(super) fn fpm(ctx: &Context<'_>) -> Option<Match> {
    let (_, hash) = ctx.name.rsplit_once('_')?;
    let entry = Entry {
        output: "build/*",
        manifests: &["fpm.toml"],
        markers: &["*/*.o.digest"],
        hint: "fpm build",
        kind: Match::build,
    };
    hex(hash.as_bytes(), 16).then(|| entry.recognize(ctx))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn complete_signatures_required() {
        let entries = crate::rules::RULES
            .iter()
            .filter_map(|(_, rule)| match rule {
                crate::rules::Rule::Entry(entry) => Some(entry),
                _ => None,
            });
        for entry in entries {
            let tmp = tempfile::tempdir().unwrap();
            let project = tmp.path();
            let output = project.join(entry.output.replace('*', "pkg"));
            let name = output.file_name().unwrap().to_str().unwrap();
            let ctx = Context {
                parent: output.parent().unwrap(),
                output: &output,
                name,
                scope: project,
            };
            for manifest in entry.manifests {
                assert!(entry.recognize(&ctx).is_none());
                let manifest = project.join(manifest.replace('*', "pkg"));
                fs::create_dir_all(manifest.parent().unwrap()).unwrap();
                fs::write(manifest, "").unwrap();
            }
            for marker in entry.markers {
                assert!(entry.recognize(&ctx).is_none(), "{name} before {marker}");
                let (marker, text) = marker.split_once('=').unwrap_or((marker, ""));
                let path = output.join(marker.trim_end_matches('/').replace('*', "pkg"));
                if marker.ends_with('/') {
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(&path, "").unwrap();
                    assert!(entry.recognize(&ctx).is_none(), "{name} file {marker}");
                    fs::remove_file(&path).unwrap();
                    fs::create_dir_all(path).unwrap();
                } else {
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    if !text.is_empty() {
                        fs::write(&path, "other").unwrap();
                        assert!(entry.recognize(&ctx).is_none(), "{name} other {marker}");
                    }
                    fs::write(path, text).unwrap();
                }
            }
            assert_eq!(entry.recognize(&ctx), Some((entry.kind)(entry.hint)));
            // A manifest above the scan root does not count.
            let scope = ctx.parent;
            let inner = Context { scope, ..ctx };
            assert_eq!(entry.recognize(&inner).is_some(), scope == project);
        }
    }
}
