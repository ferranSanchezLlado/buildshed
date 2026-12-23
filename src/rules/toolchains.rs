//! Compilers and other tools that a project downloads into its own tree.
//!
//! Each candidate is one exact release that its publisher still offers. What its
//! tool installs again under the same name may differ for `stable`, `nightly`
//! or a custom toolchain, so those are not recognized.
use super::{
    Context, Match, ancestors_in_scope, any, digits, directory, file, is_home,
    javascript::node::package_has_dependency, layout, read_text,
};
use crate::protection::Protection;
use md5::{Digest, Md5};
use std::path::Path;

/// What tells the home of any user from a project, for one who scans those of others.
const USER_FILES: &[&str] = &[
    ".profile",
    ".bash_profile",
    ".bashrc",
    ".zshrc",
    ".zshenv",
    ".zsh_history",
    ".ssh",
    "Library/Preferences",
    "NTUSER.DAT",
];

/// Claims a toolchain below `home`, the directory a tool keeps everything in,
/// but offers it only if one of `manifests` shows that `home` is a project's:
/// otherwise it is the user's own, for all projects.
fn install(ctx: &Context<'_>, home: &Path, manifests: &[&str], hint: &'static str) -> Match {
    // Even as a link, to where the user keeps them.
    let exists = |dir: &Path, name| dir.join(name).symlink_metadata().is_ok();
    let project = ancestors_in_scope(home, ctx.scope)
        .take(3)
        .take_while(|dir| !is_home(dir) && !USER_FILES.iter().any(|name| exists(dir, name)))
        .any(|dir| any(dir, manifests));
    Match::cache(hint).protected_if(!project, Protection::GlobalInstall)
}

/// Tests for `MAJOR.MINOR.PATCH`.
fn release(version: &str) -> bool {
    version.split('.').count() == 3 && version.split('.').all(digits)
}

/// Matches `.vscode-test/vscode-PLATFORM-VERSION`, where extension tests run.
/// Their settings and extensions are beside it, unless it is a portable install.
pub(super) fn vscode(ctx: &Context<'_>) -> Option<Match> {
    let project = ctx.project(&[".vscode-test"])?;
    let (_, version) = ctx.name.strip_prefix("vscode-")?.rsplit_once('-')?;
    (release(version)
        && file(ctx.output, "is-complete")
        && ["@vscode/test-electron", "@vscode/test-cli", "vscode-test"]
            .iter()
            .any(|package| package_has_dependency(project, package)))
    .then(|| {
        let portable = any(ctx.output, &["data/", "code-portable-data/"]);
        Match::cache("rerun the extension's tests (downloads VS Code, the newest unless they name a version)")
            .protected_if(portable, Protection::UnexpectedEntry)
    })
}

/// Matches `toolchains/VERSION-TARGET` whose channel manifest is of that release.
pub(super) fn rustup(ctx: &Context<'_>) -> Option<Match> {
    let home = layout(ctx.parent, &["toolchains"])?;
    let (version, _) = ctx.name.split_once('-')?;
    let manifest = "lib/rustlib/multirust-channel-manifest.toml";
    if !release(version) || !file(home, "settings.toml") || !file(ctx.output, manifest) {
        return None;
    }
    read_text(&ctx.output.join(manifest), 8 * 1024 * 1024)?
        .contains(&format!("[pkg.rust]\nversion = \"{version} ("))
        .then(|| {
            install(
                ctx,
                home,
                &["Cargo.toml", "rust-toolchain.toml", "rust-toolchain"],
                "rustup toolchain install <version> with the project's RUSTUP_HOME, then its components and targets",
            )
        })
}

/// Matches elan's `toolchains/leanprover--lean4---vVERSION`, a release or its candidate.
pub(super) fn lean(ctx: &Context<'_>) -> Option<Match> {
    let home = layout(ctx.parent, &["toolchains"])?;
    let version = ctx.name.strip_prefix("leanprover--lean4---v")?;
    let (number, label) = version.split_once('-').unwrap_or((version, ""));
    let header = "include/lean/version.h";
    if !(release(number) && (label.is_empty() || label.starts_with("rc")))
        || !file(home, "settings.toml")
        || !file(ctx.output, header)
    {
        return None;
    }
    let header = read_text(&ctx.output.join(header), 16 * 1024)?;
    let defines = |name: &str, value: &str| {
        let line = format!("#define LEAN_{name} {value}");
        header.lines().any(|found| found == line)
    };
    (["VERSION_MAJOR", "VERSION_MINOR", "VERSION_PATCH"]
        .iter()
        .zip(number.split('.'))
        .all(|(name, value)| defines(name, value))
        && defines("VERSION_IS_RELEASE", "1")
        && defines("SPECIAL_VERSION_DESC", &format!("\"{label}\"")))
    .then(|| {
        install(
            ctx,
            home,
            &["lean-toolchain", "lakefile.lean", "lakefile.toml"],
            "elan toolchain install leanprover/lean4:<version> with the project's ELAN_HOME (downloads up to 0.5 GB)",
        )
    })
}

/// Matches `wrapper/dists/gradle-VERSION-(bin|all)/HASH`. The hash is of the
/// address that the wrapper downloaded from, which must be Gradle's own.
pub(super) fn gradle(ctx: &Context<'_>) -> Option<Match> {
    let home = layout(ctx.parent, &["wrapper", "dists", "*"])?;
    let archive = ctx.parent.file_name()?.to_str()?;
    let (unpacked, _) = archive.rsplit_once('-')?;
    let url = format!("https://services.gradle.org/distributions/{archive}.zip");
    if u128::from_str_radix(ctx.name, 36) != Ok(u128::from_be_bytes(Md5::digest(url).into()))
        || !file(ctx.output, &format!("{archive}.zip.ok"))
        || !directory(ctx.output, unpacked)
    {
        return None;
    }
    // Gradle reads settings and scripts of its user from here too.
    let unpacked = ctx.output.join(unpacked);
    let customized = file(&unpacked, "gradle.properties")
        || !std::fs::read_dir(unpacked.join("init.d")).is_ok_and(|mut dir| {
            dir.all(|item| item.is_ok_and(|item| item.file_name() == "readme.txt"))
        });
    let manifests = ["gradle/wrapper/gradle-wrapper.properties"];
    Some(
        install(
            ctx,
            home,
            &manifests,
            "./gradlew with the project's GRADLE_USER_HOME (downloads Gradle)",
        )
        .protected_if(customized, Protection::UnexpectedEntry),
    )
}
