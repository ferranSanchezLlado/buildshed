//! Fixed on-disk signatures: an output name, a manifest beside it, and markers inside it.
use super::{Context, Match, any, directory, file};

/// A fixed signature: the output name, any one manifest beside it, and every
/// marker inside it. A leading `*` in `output` matches a name suffix; a
/// trailing `/` on a marker requires a directory instead of a regular file.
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
        let named = match self.output.strip_prefix('*') {
            Some(suffix) => ctx.name.ends_with(suffix),
            None => ctx.name == self.output,
        };
        (named
            && any(ctx.parent, self.manifests)
            && self
                .markers
                .iter()
                .all(|marker| match marker.strip_suffix('/') {
                    Some(dir) => directory(ctx.output, dir),
                    None => file(ctx.output, marker),
                }))
        .then(|| (self.kind)(self.hint))
    }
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
            let parent = tmp.path();
            let name = entry.output.replace('*', "pkg");
            let output = parent.join(&name);
            let ctx = Context {
                parent,
                output: &output,
                name: &name,
                scope: parent,
            };
            for manifest in entry.manifests {
                assert!(entry.recognize(&ctx).is_none());
                fs::write(parent.join(manifest), "").unwrap();
            }
            for marker in entry.markers {
                assert!(entry.recognize(&ctx).is_none(), "{name} before {marker}");
                let path = output.join(marker.trim_end_matches('/'));
                if marker.ends_with('/') {
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(&path, "").unwrap();
                    assert!(entry.recognize(&ctx).is_none(), "{name} file {marker}");
                    fs::remove_file(&path).unwrap();
                    fs::create_dir_all(path).unwrap();
                } else {
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, "").unwrap();
                }
            }
            assert_eq!(entry.recognize(&ctx), Some((entry.kind)(entry.hint)));
        }
    }
}
