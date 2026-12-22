//! Dependencies that CocoaPods installs in `Pods/`.
use super::{Context, Match, file};
use crate::fs::read_regular;
use std::path::Path;

/// Matches a `Pods/` installed from the `Podfile.lock` beside it.
///
/// `pod install` writes that lockfile a second time, as `Pods/Manifest.lock`.
/// When they differ, the lockfile does not describe what is installed.
pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    if ctx.name != "Pods" || !file(ctx.parent, "Podfile") {
        return None;
    }
    let lock = |dir: &Path, name| read_regular(&dir.join(name), 4 * 1024 * 1024);
    let installed = lock(ctx.output, "Manifest.lock")?;
    (!installed.is_empty() && lock(ctx.parent, "Podfile.lock")? == installed)
        .then(|| Match::cache("pod install --deployment"))
}

#[cfg(test)]
mod tests {
    use super::Match;
    use std::fs;

    #[test]
    fn pods_need_a_podfile_and_identical_lockfiles() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let output = root.join("Pods");
        fs::create_dir(&output).unwrap();
        let install = |podfile, lock, manifest| {
            fs::write(root.join(podfile), "").unwrap();
            fs::write(root.join("Podfile.lock"), lock).unwrap();
            fs::write(output.join("Manifest.lock"), manifest).unwrap();
            let found = crate::rules::recognize(&output, root).unwrap();
            found.map(|found| found.rule)
        };
        let lock = "PODS:\n  - SwiftyJSON (5.0.2)\n";
        assert_eq!(install("Podfile.bak", lock, lock), None);
        assert_eq!(
            install("Podfile", lock, lock),
            Some(Match::cache("pod install --deployment"))
        );
        assert_eq!(
            install("Podfile", lock, "PODS:\n  - SwiftyJSON (5.0.1)\n"),
            None
        );
        assert_eq!(install("Podfile", "", ""), None);
    }
}
