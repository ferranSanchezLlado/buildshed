//! What a clone of vcpkg keeps of the ports it built.
use crate::protection::Protection;
use crate::rules::{Context, Match, file, marker};
use std::fs::{DirEntry, read_dir};

/// Matches `buildtrees` and `packages`, which vcpkg only needs while it builds a port.
/// The packages in use are in `installed`, and `downloads` may outlive their servers.
pub(in crate::rules) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let record = match ctx.name {
        "buildtrees" => "*/*.vcpkg_abi_info.txt",
        "packages" => "*/BUILD_INFO",
        _ => return None,
    };
    if !file(ctx.parent, ".vcpkg-root") || !marker(ctx.output, record) {
        return None;
    }
    // `install --editable` unpacks a source without this suffix, for the user to change.
    let editable = |source: DirEntry| {
        let cleaned = source.file_name().as_encoded_bytes().ends_with(b".clean");
        !cleaned && source.file_type().is_ok_and(|kind| kind.is_dir())
    };
    let ports = read_dir(ctx.output).ok()?.flatten();
    let mut sources = ports.filter_map(|port| read_dir(port.path().join("src")).ok());
    let edited = sources.any(|port| port.flatten().any(editable));
    Some(
        Match::cache("vcpkg install, which builds what its binary cache lacks")
            .protected_if(edited, Protection::ModifiedDependency),
    )
}

#[test]
fn build_trees_go_unless_a_source_was_unpacked_for_editing() {
    use crate::rules::tests::matched;
    use std::fs;
    let root = tempfile::tempdir().unwrap();
    let write = |path: &str| {
        let path = root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    };
    let found = |name: &str| {
        let found = matched(&root.path().join(name), root.path());
        found.map(|rule| rule.protection)
    };
    write("buildtrees/zlib/x64-linux.vcpkg_abi_info.txt");
    write("buildtrees/zlib/src/v1.4-d8f41485d5.clean/CMakeLists.txt");
    write("packages/zlib_x64-linux/BUILD_INFO");
    write("installed/vcpkg/status");
    assert_eq!((found("buildtrees"), found("packages")), (None, None));
    write(".vcpkg-root");
    assert_eq!(
        (found("buildtrees"), found("packages")),
        (Some(None), Some(None))
    );
    assert_eq!(found("installed"), None);
    write("buildtrees/zlib/src/v1.4-d8f41485d5/CMakeLists.txt");
    assert_eq!(
        found("buildtrees"),
        Some(Some(Protection::ModifiedDependency))
    );
}
