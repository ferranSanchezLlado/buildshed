//! Root-relative names shared by scan plans and legacy recovery manifests.

use serde::Deserialize;
use std::{
    fmt, io,
    path::{Component, Path, PathBuf},
};

/// A nonempty, normalized path beneath a root. This is a lexical guarantee;
/// callers must still check symlinks and mount boundaries on the filesystem.
#[derive(Deserialize)]
#[serde(try_from = "PathBuf")]
pub(crate) struct RelativePath(PathBuf);

impl TryFrom<PathBuf> for RelativePath {
    type Error = io::Error;

    /// Accept ordinary components only, without rewriting the supplied spelling.
    ///
    /// # Examples
    /// `project/build` is valid on Unix; `project/../build` and `./build` are not.
    fn try_from(path: PathBuf) -> Result<Self, Self::Error> {
        let normalized: PathBuf = path.components().collect();
        if path.as_os_str().is_empty()
            || normalized.as_os_str() != path.as_os_str()
            || path.as_os_str().as_encoded_bytes().contains(&0)
            || !path
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid relative path: {path:?}"),
            ));
        }
        Ok(Self(path))
    }
}

impl RelativePath {
    /// Borrow the validated spelling without resolving it on disk.
    pub(crate) fn as_path(&self) -> &Path {
        &self.0
    }
}

impl fmt::Debug for RelativePath {
    /// Quote the path using the platform's native `Path` debug representation.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_is_identical_for_scanned_and_deserialized_paths() {
        for path in [
            "",
            ".",
            "../outside",
            "project/../outside",
            "name\0suffix",
            "/absolute",
        ] {
            assert!(RelativePath::try_from(PathBuf::from(path)).is_err());
            assert!(serde_json::from_value::<RelativePath>(serde_json::json!(path)).is_err());
        }
        let path = Path::new("project").join("build");
        assert_eq!(
            RelativePath::try_from(path.clone()).unwrap().as_path(),
            path
        );
    }
}
