//! Node.js dependency installs and selected bundler caches.
use crate::protection::Protection;
use crate::rules::{
    Context, Last, Match, all, any, directory, file, holds, holds_only, layout, lower_hex, owner,
    read_json, read_text, remote,
};
use rayon::prelude::*;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap, HashSet, hash_map::Entry},
    ffi::OsStr,
    fs, io,
    path::{MAIN_SEPARATOR, Path},
    time::Duration,
};

pub(crate) const STATE_LIMIT: u64 = 32 * 1024 * 1024;

// These packages use the conventional `find-cache-dir` location
// `node_modules/.cache/<package>`. Keep this an explicit allowlist: the
// directory name alone is not evidence that arbitrary user data is disposable.
const TOOL_CACHES: &[&str] = &[
    "babel-loader",
    "terser-webpack-plugin",
    "webpack",
    "eslint-loader",
    "stylelint-webpack-plugin",
    "storybook",
];

/// The lockfile beside `node_modules`, what that package manager writes inside
/// it, and the command that restores it.
const INSTALLS: &[(&str, &[&str], &str)] = &[
    ("package-lock.json", &[".package-lock.json"], "npm ci"),
    ("npm-shrinkwrap.json", &[".package-lock.json"], "npm ci"),
    (
        "yarn.lock",
        &[".yarn-state.yml"],
        "yarn install --immutable",
    ),
    // `nodeLinker: pnpm` writes no state file.
    (
        "yarn.lock",
        &[".package-map.json", ".store/"],
        "yarn install --immutable",
    ),
    (
        "yarn.lock",
        &[".yarn-integrity"],
        "yarn install --frozen-lockfile (Yarn Classic)",
    ),
    (
        "pnpm-lock.yaml",
        &[".modules.yaml"],
        "pnpm install --frozen-lockfile",
    ),
    (
        "deno.lock",
        &[".deno/.setup-cache.bin"],
        "deno install --frozen",
    ),
];

/// npm's own record of what it installed, inside `node_modules`.
pub(crate) const HIDDEN_LOCK: &str = ".package-lock.json";

/// Where a manifest or a record names the packages that it needs.
const DEPENDENCIES: [&str; 4] = [
    "dependencies",
    "devDependencies",
    "optionalDependencies",
    "peerDependencies",
];

/// The hint for an install without a lockfile, which goes only because `clean`
/// saves [`HIDDEN_LOCK`] first.
pub(crate) const UNLOCKED: &str = "npm install, with the versions that clean saves";

/// The lockfile of a workspace, the state file in the root's `node_modules` that also
/// names those of its members, and the command that restores them all.
const WORKSPACES: &[(&str, &str, &str)] = &[
    (
        "package-lock.json",
        "node_modules/.package-lock.json",
        "npm ci in the workspace root",
    ),
    (
        "yarn.lock",
        "node_modules/.yarn-state.yml",
        "yarn install --immutable in the workspace root",
    ),
    (
        "yarn.lock",
        "node_modules/.yarn-integrity",
        "yarn install --frozen-lockfile in the workspace root (Yarn Classic)",
    ),
    (
        PNPM_LOCK,
        "node_modules/.modules.yaml",
        "pnpm install --frozen-lockfile in the workspace root",
    ),
];

const PNPM_LOCK: &str = "pnpm-lock.yaml";

/// What Finder, npm, Yarn and common tools keep in `node_modules` beside packages. No
/// package starts with a dot.
const HIDDEN: &[&str] = &[
    ".DS_Store",
    ".astro",
    ".bin",
    ".cache",
    ".prisma",
    ".vite",
    ".vite-temp",
    ".vitest",
];

pub(crate) const DOCUSAURUS: &[&str] = &[
    "docusaurus.config.ts",
    "docusaurus.config.js",
    "docusaurus.config.mjs",
    "docusaurus.config.cjs",
];

const RUSH: &str = "rush install";

/// Where package managers keep the tools a user installed globally. Each is an
/// ordinary project with a lockfile, but deleting its packages breaks commands.
const GLOBAL_PROJECTS: &[&[&str]] = &[
    // pnpm 10 and earlier in its default directory: a custom `global-dir`
    // leaves only the `5`, which could be any project.
    &["global", "5"],
    // pnpm 11 and later under any `global-dir`.
    &["v11", "*"],
    // Yarn Classic, on Windows in `Yarn/Data`; not a custom `global-folder`.
    &["yarn", "global"],
    &["Yarn", "Data", "global"],
    // Bun under any `BUN_INSTALL`; not a custom `globalDir`.
    &["install", "global"],
];

/// Matches Node dependency installs and Parcel/Next.js generated caches.
pub(crate) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    let (parent, output) = (ctx.parent, ctx.output);
    match ctx.name {
        ".parcel-cache"
            if file(output, "data.mdb")
                && file(output, "lock.mdb")
                && file(parent, "package.json")
                && (file(parent, ".parcelrc") || package_has_dependency(parent, "parcel")) =>
        {
            return Ok(Some(Match::build("rerun the Parcel build")));
        }
        ".next" if next_output(parent, output) => {
            return Ok(Some(Match::cache("next build or next dev")));
        }
        "cache"
            if ctx
                .project(&[".turbo"])
                .is_some_and(|project| any(project, &["turbo.json", "turbo.jsonc"]))
                && turbo_artifacts(output)? =>
        {
            return Ok(Some(Match::cache("rerun the turbo tasks")));
        }
        "cache"
            if ctx
                .project(&[".angular"])
                .is_some_and(|project| file(project, "angular.json"))
                && holds(output, |path| path.ends_with(".tsbuildinfo"), 4) =>
        {
            return Ok(Some(Match::cache("ng build or ng serve")));
        }
        // The database in `workspace-data` names what `cache` holds. Without the latter
        // alone, Nx reports success and restores nothing.
        ".nx"
            if file(parent, "nx.json")
                && directory(output, "cache/terminalOutputs")
                && holds_only(output, |name| matches!(name, "cache" | "workspace-data")) =>
        {
            return Ok(Some(Match::cache("rerun the Nx tasks")));
        }
        // Its application may hold a `package.json` of its own.
        name if name.ends_with("-unpacked") && electron_builder(ctx) => {
            let only = !packaged(parent, output);
            let found = Match::cache("rerun electron-builder");
            return Ok(Some(found.protected_if(only, Protection::ReleaseBuild)));
        }
        "webpack"
            if file(output, "client-production/index.pack")
                && layout(parent, &[".next", "cache"]).is_some_and(|project| {
                    file(project, "package.json")
                        && any(
                            project,
                            &["next.config.js", "next.config.mjs", "next.config.ts"],
                        )
                        && file(project, ".next/BUILD_ID")
                }) =>
        {
            return Ok(Some(Match::build("rerun the Next.js webpack build")));
        }
        "out" if next_export(parent, output) => {
            let hint = "next build with the settings of a static export";
            return Ok(Some(Match::build(hint).first()));
        }
        // `docusaurus build` empties it first.
        "build"
            if any(parent, DOCUSAURUS)
                && read_text(&output.join("404.html"), 1024 * 1024)
                    .is_some_and(|page| page.contains("content=\"Docusaurus v")) =>
        {
            return Ok(Some(Match::build("docusaurus build")));
        }
        "temp"
            if ctx
                .project(&["common"])
                .is_some_and(|project| rush_installed(project, output)) =>
        {
            return Ok(Some(install(RUSH, &output.join("node_modules"))));
        }
        _ => {}
    }

    let manifests = ["package.json", "deno.json", "deno.jsonc"];
    if ctx.name != "node_modules" || !any(parent, &manifests) {
        return Ok(None);
    }
    if GLOBAL_PROJECTS
        .iter()
        .any(|names| layout(parent, names).is_some())
    {
        let install = Match::cache("reinstall the global packages");
        return Ok(Some(install.protected(Protection::GlobalInstall)));
    }
    for (lockfile, markers, hint) in INSTALLS {
        if file(parent, lockfile) && all(output, markers) {
            // Rush installs with a lockfile that it generates. A subspace has its own.
            let rush = [&["common", "temp"][..], &["common", "temp", "*"]]
                .iter()
                .any(|names| layout(parent, names).is_some_and(|dir| file(dir, "rush.json")));
            return Ok(Some(install(if rush { RUSH } else { hint }, output)));
        }
    }
    if let Some(hint) = member_install(ctx) {
        return Ok(Some(install(hint, output).first()));
    }
    let bun = file(parent, "bun.lock") && directory(output, ".bun/node_modules");
    if bun && bun_install(output)? {
        return Ok(Some(install("bun install --frozen-lockfile", output)));
    }
    if let Some(hint) = bun_hoisted(ctx).or_else(|| old_npm(parent, output)) {
        return Ok(Some(install(hint, output)));
    }
    let locked = INSTALLS.iter().any(|(lockfile, ..)| file(parent, lockfile))
        || any(parent, &["bun.lock", "bun.lockb"]);
    let recorded = !locked && hidden_lock_is_current(parent, output).is_some();
    Ok(recorded.then(|| Match::cache(UNLOCKED)))
}

/// Requires what npm itself does before it trusts [`HIDDEN_LOCK`] (`assertNoNewer`
/// in `@npmcli/arborist`): no package is missing, unlisted, or newer than that file.
/// Nothing unknown may lie beside the packages either, linked ones must lie in the
/// project, the others must come from elsewhere, and `package.json` must lead to each:
/// npm would not install those added with `--no-save` again.
fn hidden_lock_is_current(project: &Path, output: &Path) -> Option<()> {
    let path = output.join(HIDDEN_LOCK);
    let lock = read_json(&path, STATE_LIMIT)?;
    let packages = lock["packages"].as_object()?;
    // npm allows for this much jitter.
    let written = fs::metadata(&path).ok()?.modified().ok()? + Duration::from_millis(10);
    let mut seen = HashSet::new();
    let mut rest = vec![output.to_owned()];
    while let Some(dir) = rest.pop() {
        let name = relative(project, &dir)?;
        let last = dir.file_name()?.to_str()?;
        let container = last == "node_modules" || last.starts_with('@');
        if fs::metadata(&dir).ok()?.modified().ok()? > written
            || !container && !packages.contains_key(&name)
        {
            return None;
        }
        seen.insert(name);
        let inner = if container {
            dir
        } else {
            dir.join("node_modules")
        };
        if !inner.exists() {
            continue;
        }
        for entry in fs::read_dir(inner).ok()? {
            let entry = entry.ok()?;
            let (path, kind) = (entry.path(), entry.file_type().ok()?);
            if kind.is_symlink() {
                let (name, target) = (relative(project, &path)?, path.canonicalize().ok()?);
                if packages.get(&name)?["link"] != true || !target.is_dir() {
                    return None;
                }
                seen.insert(name);
                if !seen.contains(&relative(project, &target)?) {
                    rest.push(target);
                }
            } else if kind.is_dir() && !entry.file_name().as_encoded_bytes().starts_with(b".") {
                rest.push(path);
            } else if container
                && entry.file_name() != HIDDEN_LOCK
                && !HIDDEN.iter().any(|name| entry.file_name() == *name)
            {
                return None;
            }
        }
    }
    let manifest = read_json(&project.join("package.json"), 1024 * 1024)?;
    let (mut asked, mut rest) = (vec![("", &manifest)], HashMap::new());
    for (path, package) in packages {
        let kept = match package["resolved"].as_str() {
            // The archive may lie in an output, and go with it.
            Some(url) => !url.starts_with("file:"),
            // Put there by hand, unless it is the project's own or bundled in a package.
            None => path.matches("node_modules/").count() != 1,
        };
        if !kept || !seen.contains(path) {
            return None;
        }
        // npm links the workspaces without being asked.
        let target = package["resolved"]
            .as_str()
            .filter(|_| package["link"] == true);
        if target.is_some_and(|dir| is_workspace(&manifest, dir)) || !path.contains("node_modules/")
        {
            asked.push((path, package));
        } else {
            rest.insert(path, package);
        }
    }
    while let Some((path, package)) = asked.pop() {
        for kind in DEPENDENCIES {
            for name in package[kind]
                .as_object()
                .into_iter()
                .flat_map(|names| names.keys())
            {
                // npm does not install an optional peer by itself.
                if kind == "peerDependencies"
                    && package["peerDependenciesMeta"][name]["optional"] == true
                {
                    continue;
                }
                // The one that Node finds, not another version elsewhere.
                let found = Path::new(path).ancestors().find_map(|dir| {
                    let dir = dir.to_str().filter(|dir| !dir.is_empty());
                    let dir = dir.map(|dir| format!("{dir}/")).unwrap_or_default();
                    packages.get_key_value(&format!("{dir}node_modules/{name}"))
                });
                if let Some((path, package)) = found
                    && rest.remove(path).is_some()
                {
                    asked.push((path, package));
                }
            }
        }
    }
    rest.is_empty().then_some(())
}

/// Whether `manifest` names the workspace `dir`, itself or as `parent/*`. Other patterns
/// are not understood.
fn is_workspace(manifest: &Value, dir: &str) -> bool {
    let list = &manifest["workspaces"];
    let list = list.as_array().or_else(|| list["packages"].as_array());
    let patterns = || list.into_iter().flatten().filter_map(|text| text.as_str());
    let parent = dir.rsplit_once('/').map(|(parent, _)| parent);
    !patterns().any(|pattern| pattern.starts_with('!'))
        && patterns().any(|pattern| {
            let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
            pattern == dir || parent.is_some() && pattern.strip_suffix("/*") == parent
        })
}

/// `path` as lockfiles spell it, or `None` outside `project`.
fn relative(project: &Path, path: &Path) -> Option<String> {
    let path = path.strip_prefix(project).ok()?.to_str()?;
    Some(path.replace(MAIN_SEPARATOR, "/"))
}

/// The `node_modules` directory `modules`, or an output that holds it.
fn install(hint: &'static str, modules: &Path) -> Match {
    // `pnpm patch` unpacks the package to edit here until `patch-commit`.
    let patching = directory(modules, ".pnpm_patches");
    // The results that Evalite got from language models, which cost money.
    let results = directory(modules, ".evalite");
    Match::cache(hint)
        .protected_if(results, Protection::LocalData)
        .protected_if(patching, Protection::UnexpectedEntry)
}

/// Returns the command that restores the `node_modules` of a workspace member, if the
/// state file in the root's names it and every package at its top.
fn member_install(ctx: &Context<'_>) -> Option<&'static str> {
    let locks = ["package-lock.json", "yarn.lock", PNPM_LOCK];
    let root = owner(ctx.parent.parent()?, ctx.scope, &locks)?;
    let (lock, state, hint) = WORKSPACES
        .iter()
        .find(|(lock, state, _)| file(root, lock) && file(root, state))?;
    // Every member needs both files.
    static STATES: [Last<BTreeSet<String>>; 2] = [Last::new(), Last::new()];
    let pnpm = *lock == PNPM_LOCK;
    let paths = |state: &[u8]| listed_paths(state, pnpm);
    let state = STATES[usize::from(pnpm)].read(&root.join(state), STATE_LIMIT, paths)?;
    static LOCK: Last<HashMap<String, HashSet<String>>> = Last::new();
    let lock = if pnpm {
        Some(LOCK.read(&root.join(PNPM_LOCK), STATE_LIMIT, pnpm_links)?)
    } else {
        None
    };
    let links = match &lock {
        Some(members) => Some(members.get(&relative(root, ctx.parent)?)?),
        None => None,
    };
    let path = relative(root, ctx.output)?;
    // Yarn Classic lists the directories, the others each package.
    let listed = state.contains(&path);
    let below = format!("{path}/");
    let packages: HashSet<_> = state
        .range(below.clone()..)
        .map_while(|path| path.strip_prefix(&below))
        .collect();
    let package = |name: &str| {
        packages.contains(name)
            || links.is_some_and(|links| links.contains(name)) && ctx.output.join(name).is_symlink()
    };
    let known = |name: &str| {
        HIDDEN.contains(&name)
            || listed && !name.starts_with('.')
            || package(name)
            || name.starts_with('@')
                && holds_only(&ctx.output.join(name), |inner| {
                    package(&format!("{name}/{inner}"))
                })
    };
    let any = listed || !packages.is_empty() || links.is_some_and(|links| !links.is_empty());
    (any && holds_only(ctx.output, known)).then_some(hint)
}

/// The paths in quotes in a state file. That of `pnpm` is JSON since version 11, and YAML
/// before, where the packages of `nodeLinker: hoisted` are the items of lists.
fn listed_paths(state: &[u8], pnpm: bool) -> Option<BTreeSet<String>> {
    let state = std::str::from_utf8(state).ok()?;
    let quoted = state.lines().flat_map(|line| {
        let item = line.strip_prefix("    - ").filter(|_| pnpm);
        item.into_iter().chain(line.split('"').skip(1))
    });
    let paths = quoted.filter(|path| path.contains("node_modules"));
    Some(paths.map(str::to_owned).collect())
}

/// The packages that pnpm links into the `node_modules` of each member, from `importers`
/// in its lockfile.
fn pnpm_links(lock: &[u8]) -> Option<HashMap<String, HashSet<String>>> {
    let key = |line: &str, indent| {
        let line = line.strip_prefix(indent)?;
        let (key, _) = line.split_once(':')?;
        (!key.starts_with(' ')).then(|| key.trim_matches('\'').to_owned())
    };
    // pnpm's own version is locked first, in a document of the same form.
    let (_, importers) = std::str::from_utf8(lock)
        .ok()?
        .rsplit_once("\nimporters:")?;
    let (mut members, mut member) = (HashMap::new(), None);
    for line in importers.lines().skip(1) {
        if let Some(name) = key(line, "  ") {
            member = match members.entry(name) {
                Entry::Vacant(entry) => Some(entry.insert(HashSet::new())),
                Entry::Occupied(_) => None,
            };
        } else if line.starts_with("    ") {
            if let (Some(links), Some(name)) = (&mut member, key(line, "      ")) {
                links.insert(name);
            }
        } else if line.is_empty() || line.starts_with(' ') {
            member = None;
        } else {
            break;
        }
    }
    Some(members)
}

/// Tests for the `common/temp` that `rush install` filled for this very `project`,
/// and that `rush purge` empties: package manager, store and `node_modules`.
fn rush_installed(project: &Path, output: &Path) -> bool {
    file(project, "rush.json")
        && read_json(&output.join("last-install.flag"), 64 * 1024)
            .is_some_and(|flag| is_path(&flag["rushJsonFolder"], project))
}

/// Tests that a tool recorded the canonical path `dir` in `value`.
fn is_path(value: &Value, dir: &Path) -> bool {
    let recorded = value.as_str().map(Path::new);
    recorded.is_some_and(|path| path.canonicalize().is_ok_and(|path| path == dir))
}

/// Tests for a nonempty directory of nothing but Turborepo's cached task
/// outputs, each named after the 16-digit hash of its task.
fn turbo_artifacts(output: &Path) -> io::Result<bool> {
    let mut found = false;
    for entry in fs::read_dir(output)? {
        let name = entry?.file_name();
        let parts = name.to_str().and_then(|name| name.split_at_checked(16));
        if !parts.is_some_and(|(hash, kind)| {
            lower_hex(hash.as_bytes(), 16)
                && matches!(kind, ".tar.zst" | "-meta.json" | "-manifest.json")
        }) {
            return Ok(false);
        }
        found = true;
    }
    Ok(found)
}

/// Tests for the output of `next build`, or of `next dev` since Next.js 16.
///
/// By default `next build` itself empties `.next` apart from its own caches, so
/// nothing else can be kept there. A deployed copy, such as `.next/standalone`,
/// has the same manifest and output but cannot rebuild it: its `app/` is
/// missing or holds only data that the pages read, so look for their source.
fn next_output(project: &Path, output: &Path) -> bool {
    let built = [
        "server/",
        "BUILD_ID",
        "routes-manifest.json",
        "required-server-files.json",
    ];
    let served = ["dev/server/", "dev/build-manifest.json"];
    (all(output, &built) || all(output, &served))
        && package_has_dependency(project, "next")
        && [
            ("app", is_route as fn(&Path) -> bool),
            ("src/app", is_route),
            ("pages", is_script),
            ("src/pages", is_script),
        ]
        .iter()
        .any(|&(dir, wanted)| directory(project, dir) && holds(&project.join(dir), wanted, 4))
}

/// What electron-builder makes of an unpacked application.
const INSTALLERS: &[&str] = &[
    ".exe",
    ".msi",
    ".appx",
    ".AppImage",
    ".deb",
    ".rpm",
    ".snap",
    ".flatpak",
    ".pacman",
    ".zip",
    ".7z",
    ".gz",
    ".xz",
];

/// Whether `dir` holds an installer that is newer than the application in `unpacked`.
/// Without one, as with `--dir`, that is all there is of its version.
fn packaged(dir: &Path, unpacked: &Path) -> bool {
    let written = |path: &Path| path.metadata().ok()?.modified().ok();
    let own = ["app.asar", "app"].map(|name| written(&unpacked.join("resources").join(name)));
    let application = own.into_iter().flatten().max();
    let newer = |path: &Path| {
        let name = path.to_string_lossy();
        INSTALLERS.iter().any(|kind| name.ends_with(kind)) && written(path) >= application
    };
    application.is_some() && holds(dir, newer, 0)
}

/// Tests for an application that electron-builder put together, in `dist` or another
/// directory with its log.
fn electron_builder(ctx: &Context<'_>) -> bool {
    let logs = ["builder-debug.yml", "builder-effective-config.yaml"];
    any(ctx.parent, &logs)
        && all(
            ctx.output,
            &["LICENSE.electron.txt", "resources.pak", "resources/"],
        )
        && ctx
            .project(&["*"])
            .is_some_and(|project| package_has_dependency(project, "electron-builder"))
}

/// Tests for the static export of the build in `.next`, which records its directory
/// and has its ID in there too, unless something else has replaced the export.
fn next_export(project: &Path, output: &Path) -> bool {
    let build = project.join(".next");
    read_json(&build.join("export-detail.json"), 64 * 1024)
        .is_some_and(|export| export["success"] == true && is_path(&export["outDirectory"], output))
        && read_text(&build.join("BUILD_ID"), 1024)
            .is_some_and(|id| file(output, &format!("_next/static/{id}/_buildManifest.js")))
        && next_output(project, &build)
}

fn is_script(path: &Path) -> bool {
    let extension = path.extension().and_then(OsStr::to_str);
    matches!(extension, Some("js" | "jsx" | "ts" | "tsx"))
}

/// Tests for a file that the App Router compiles; others may be mere data.
fn is_route(path: &Path) -> bool {
    let stem = path.file_stem().and_then(OsStr::to_str);
    is_script(path) && matches!(stem, Some("page" | "layout" | "route"))
}

/// Requires one registry package laid out as `.bun/NAME@VERSION/node_modules/NAME`.
///
/// Bun's isolated linker stores packages there; a lockfile alone says nothing
/// about who built this particular install.
fn bun_install(output: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(output.join(".bun"))? {
        let entry = entry?;
        let basename = entry.file_name();
        if entry.file_type()?.is_dir()
            && let Some((package, version)) = basename.to_str().and_then(|s| s.rsplit_once('@'))
            && !version.is_empty()
            && !package.is_empty()
            && package != "."
            && package != ".."
            && package
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            && file(
                &entry.path(),
                &format!("node_modules/{package}/package.json"),
            )
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Bun's hoisted linker leaves nothing of its own in `node_modules`, of a project or a
/// workspace member, so every package must be one that `bun.lock` names. Where it lies
/// does not count: another version of Bun may have placed them for the lockfile.
fn bun_hoisted(ctx: &Context<'_>) -> Option<&'static str> {
    let root = owner(ctx.parent, ctx.scope, &["bun.lock"])?;
    let text = read_text(&root.join("bun.lock"), STATE_LIMIT)?;
    // JSON with trailing commas.
    let lock: Value = serde_json_lenient::from_str(&text).ok()?;
    lock["workspaces"].get(relative(root, ctx.parent)?)?;
    let packages = lock["packages"].as_object()?.iter();
    let locked: HashSet<_> = packages
        .filter_map(|(path, package)| Some((last_name(path), package[0].as_str()?)))
        .collect();
    let elsewhere: HashSet<_> = locked
        .iter()
        .filter(|(_, id)| {
            let source = id.get(1..).and_then(|id| id.split_once('@'));
            source.is_some_and(|(_, source)| hosted(source))
        })
        .map(|(name, _)| *name)
        .collect();
    let known = |name: &str, dir: &Path, manifest: &Value| {
        if manifest.is_null() {
            let target = dir.canonicalize().ok()?;
            let id = format!("{name}@workspace:{}", relative(root, &target)?);
            return Some(locked.contains(&(name, &id)));
        }
        let version = manifest["version"].as_str()?.trim_start_matches('v');
        let id = format!("{}@{version}", manifest["name"].as_str()?);
        Some(elsewhere.contains(name) || locked.contains(&(name, &id)))
    };
    (only_known(ctx.output, &known)? > 0).then_some(if root == ctx.parent {
        "bun install --frozen-lockfile"
    } else {
        "bun install --frozen-lockfile in the workspace root"
    })
}

/// The package that a path of nested ones such as `a/@b/c` leads to.
fn last_name(path: &str) -> &str {
    let last = path.rfind('/').unwrap_or(0);
    let scope = path[..last].rfind('/').map_or(0, |at| at + 1);
    if path[scope..].starts_with('@') {
        &path[scope..]
    } else {
        path[last..].trim_start_matches('/')
    }
}

/// npm 6 and older keep no list of what they installed, but write into each
/// `package.json` where it came from. The lockfile must say the same.
fn old_npm(project: &Path, output: &Path) -> Option<&'static str> {
    let lock = ["npm-shrinkwrap.json", "package-lock.json"]
        .iter()
        .find_map(|name| read_json(&project.join(name), STATE_LIMIT))?;
    let (mut locked, mut rest) = (HashSet::new(), vec![&lock["dependencies"]]);
    while let Some(packages) = rest.pop() {
        for (name, package) in packages.as_object().into_iter().flatten() {
            let from = package["resolved"].as_str().or(package["version"].as_str());
            let hash = package["integrity"].as_str().unwrap_or_default();
            locked.insert((name.as_str(), from?, hash));
            rest.push(&package["dependencies"]);
        }
    }
    let known = |name: &str, dir: &Path, manifest: &Value| {
        if manifest.is_null() {
            let target = dir.canonicalize().ok()?;
            let from = format!("file:{}", relative(project, &target)?);
            return Some(locked.contains(&(name, &from, "")));
        }
        let from = manifest["_resolved"].as_str()?;
        let hash = manifest["_integrity"].as_str().unwrap_or_default();
        Some(hosted(from) && locked.contains(&(name, from, hash)))
    };
    (only_known(output, &known)? > 0).then_some("npm ci")
}

/// Whether a package comes from elsewhere, not from a path here.
fn hosted(source: &str) -> bool {
    remote(source) || source.starts_with("github:")
}

/// Counts the packages in `modules`, a `node_modules`, and in those of its packages.
/// `None` if `known` rejects one, given its name, path and `package.json`, null for a
/// link, or if anything but [`HIDDEN`] lies beside them.
fn only_known(modules: &Path, known: &Known) -> Option<usize> {
    known_in(modules, modules, "", known)
}

type Known<'a> = dyn Fn(&str, &Path, &Value) -> Option<bool> + Sync + 'a;

/// [`only_known`] for `dir`, a `node_modules` in `top` or the `scope` in one. Reads the
/// packages in parallel, as there can be thousands.
fn known_in(top: &Path, dir: &Path, scope: &str, known: &Known) -> Option<usize> {
    let entries: Vec<_> = fs::read_dir(dir).ok()?.collect();
    let count = |entry: io::Result<fs::DirEntry>| {
        let entry = entry.ok()?;
        let (path, kind) = (entry.path(), entry.file_type().ok()?);
        let name = format!("{scope}{}", entry.file_name().to_str()?);
        // `install` keeps the latter.
        if HIDDEN.contains(&name.as_str()) || dir == top && name == ".evalite" {
            return Some(0);
        }
        if kind.is_dir() && scope.is_empty() && name.starts_with('@') {
            return known_in(top, &path, &format!("{name}/"), known);
        }
        let manifest = if kind.is_symlink() {
            Value::Null
        } else {
            read_json(&path.join("package.json"), 1024 * 1024)?
        };
        if !known(&name, &path, &manifest)? {
            return None;
        }
        // What a package bundles is part of it, and need not agree with the lockfile.
        let bundles = ["bundleDependencies", "bundledDependencies"]
            .iter()
            .any(|key| !matches!(manifest[key], Value::Null | Value::Bool(false)));
        let inner = path.join("node_modules");
        let inner = if kind.is_dir() && inner.is_dir() && !bundles {
            known_in(top, &inner, "", known)?
        } else {
            0
        };
        Some(1 + inner)
    };
    let counts = entries.into_par_iter().map(count);
    counts.try_reduce(|| 0, |a, b| Some(a + b))
}

/// Matches an allowlisted tool cache or Vite's dependency cache.
///
/// The candidate must sit directly inside the cache directory, and the manifest
/// immediately above that `node_modules` must declare the tool.
pub(crate) fn tool_cache(ctx: &Context<'_>) -> Option<Match> {
    if let Some(project) = ctx.project(&["node_modules", ".cache"]) {
        return (TOOL_CACHES.contains(&ctx.name) && package_has_dependency(project, ctx.name))
            .then(|| Match::cache("rerun the Node.js build or tool"));
    }

    // The scanner candidate is the deps directory, not its metadata file.
    let project = ctx.project(&["node_modules", ".vite"])?;
    (ctx.name == "deps"
        && file(ctx.output, "_metadata.json")
        && package_has_dependency(project, "vite"))
    .then(|| Match::cache("rerun the Vite dependency optimizer"))
}

/// Checks for a direct dependency on `package` in the project's manifest.
pub(crate) fn package_has_dependency(project: &Path, package: &str) -> bool {
    let Some(manifest) = read_json(&project.join("package.json"), 1024 * 1024) else {
        return false;
    };
    ["dependencies", "devDependencies", "optionalDependencies"]
        .iter()
        .any(|section| {
            manifest[section]
                .get(package)
                .is_some_and(|value| value.is_string())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn globally_installed_tools_are_not_a_project() {
        let temp = tempfile::tempdir().unwrap();
        for (project, expected) in [
            ("pnpm/global/5", Some(Protection::GlobalInstall)),
            ("pnpm/global/v11/1a2b", Some(Protection::GlobalInstall)),
            (".config/yarn/global", Some(Protection::GlobalInstall)),
            ("Yarn/Data/global", Some(Protection::GlobalInstall)),
            ("tools/v11/1a2b", Some(Protection::GlobalInstall)),
            (".bun/install/global", Some(Protection::GlobalInstall)),
            ("tools/install/global", Some(Protection::GlobalInstall)),
            ("packages/global", None),
            ("global/app", None),
            ("global/5/app", None),
        ] {
            let project = temp.path().join(project);
            let output = project.join("node_modules");
            fs::create_dir_all(&output).unwrap();
            for file in ["package.json", "yarn.lock", "node_modules/.yarn-integrity"] {
                fs::write(project.join(file), "{}").unwrap();
            }
            let found = crate::rules::recognize(&output, &project).unwrap().unwrap();
            assert_eq!(found.rule.protection, expected, "{project:?}");
        }
    }

    #[test]
    fn tool_caches_require_exact_dependency_and_conventional_location() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let cache = root.join("node_modules/.cache/webpack");
        fs::create_dir_all(&cache).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"devDependencies":{"webpack":"^5"}}"#,
        )
        .unwrap();
        assert_eq!(
            crate::rules::recognize(&cache, root)
                .unwrap()
                .map(|found| found.rule),
            Some(Match::cache("rerun the Node.js build or tool"))
        );

        fs::write(
            root.join("package.json"),
            r#"{"dependencies":{"webpack":"^5"}}"#,
        )
        .unwrap();
        let nested = root.join("packages/app/node_modules/.cache/webpack");
        fs::create_dir_all(&nested).unwrap();
        fs::write(
            root.join("packages/app/package.json"),
            r#"{"dependencies":{"webpack":"^5"}}"#,
        )
        .unwrap();
        assert!(crate::rules::recognize(&nested, root).unwrap().is_some());

        let counterfeit = root.join("node_modules/.cache/user-data");
        fs::create_dir(&counterfeit).unwrap();
        assert_eq!(crate::rules::recognize(&counterfeit, root).unwrap(), None);
    }

    #[test]
    fn turbo_cache_needs_only_artifacts_and_an_in_scope_config() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let state = root.join(".turbo");
        let output = state.join("cache");
        fs::create_dir_all(&output).unwrap();
        fs::write(root.join("turbo.jsonc"), "").unwrap();
        fs::write(state.join("config.json"), "{}").unwrap();
        let found = |path: &Path, scope: &Path| {
            let found = crate::rules::recognize(path, scope).unwrap();
            found.map(|found| found.rule)
        };
        assert_eq!(found(&output, root), None);
        for name in [
            "de1a4d6b8aa29f90.tar.zst",
            "de1a4d6b8aa29f90-meta.json",
            "de1a4d6b8aa29f90-manifest.json",
        ] {
            fs::write(output.join(name), "").unwrap();
        }
        assert_eq!(
            found(&output, root),
            Some(Match::cache("rerun the turbo tasks"))
        );
        assert_eq!(found(&output, &state), None);
        assert_eq!(found(&state, root), None);
        fs::write(output.join("notes.txt"), "").unwrap();
        assert_eq!(found(&output, root), None);
    }

    #[test]
    fn a_pnpm_patch_in_progress_protects_the_install() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let output = root.join("node_modules");
        fs::create_dir(&output).unwrap();
        for name in [
            "package.json",
            "pnpm-lock.yaml",
            "node_modules/.modules.yaml",
        ] {
            fs::write(root.join(name), "").unwrap();
        }
        let protection = || {
            let found = crate::rules::recognize(&output, root).unwrap().unwrap();
            found.rule.protection
        };
        assert_eq!(protection(), None);
        fs::create_dir_all(output.join(".pnpm_patches/is-odd@3.0.1")).unwrap();
        assert_eq!(protection(), Some(Protection::UnexpectedEntry));
        fs::rename(output.join(".pnpm_patches"), output.join(".evalite")).unwrap();
        assert_eq!(protection(), Some(Protection::LocalData));
    }

    #[test]
    fn vite_metadata_is_not_matched_outside_documented_path_or_without_manifest() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let deps = root.join("node_modules/.vite/deps");
        fs::create_dir_all(&deps).unwrap();
        fs::write(deps.join("_metadata.json"), "{}").unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"devDependencies":{"vite":"^5"}}"#,
        )
        .unwrap();
        let recognize_deps = || crate::rules::recognize(&deps, root).unwrap();
        assert!(recognize_deps().is_some());
        fs::write(root.join("package.json"), "{}").unwrap();
        assert!(recognize_deps().is_none());
    }

    #[test]
    fn parcel_cache_requires_its_project_and_both_lmdb_markers() {
        let project = tempfile::tempdir().unwrap();
        let parent = project.path();
        let output = parent.join(".parcel-cache");
        fs::create_dir(&output).unwrap();
        fs::write(parent.join("package.json"), "{}").unwrap();
        fs::write(output.join("data.mdb"), "").unwrap();
        fs::write(output.join("lock.mdb"), "").unwrap();
        let ctx = Context {
            parent,
            output: &output,
            name: ".parcel-cache",
            scope: parent,
        };
        assert_eq!(recognize(&ctx).unwrap(), None);
        let expected = Some(Match::build("rerun the Parcel build"));
        let parcel = r#"{"devDependencies":{"parcel":"^2"}}"#;
        fs::write(parent.join("package.json"), parcel).unwrap();
        assert_eq!(recognize(&ctx).unwrap(), expected);
        fs::write(parent.join("package.json"), "{}").unwrap();
        fs::write(parent.join(".parcelrc"), "{}").unwrap();
        assert_eq!(recognize(&ctx).unwrap(), expected);
        fs::remove_file(output.join("lock.mdb")).unwrap();
        assert_eq!(recognize(&ctx).unwrap(), None);
    }

    #[test]
    fn next_output_requires_build_markers_page_sources_and_the_dependency() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let output = root.join(".next");
        let manifest = root.join("package.json");
        let next = r#"{"dependencies":{"next":"^16"}}"#;
        let layout = root.join("src/app/[lang]/layout.tsx");
        fs::write(&manifest, next).unwrap();
        fs::create_dir_all(layout.parent().unwrap()).unwrap();
        fs::write(&layout, "").unwrap();
        fs::create_dir_all(output.join("server")).unwrap();
        let decide = || {
            crate::rules::recognize(&output, root)
                .unwrap()
                .map(|found| found.rule)
        };
        let expected = Some(Match::cache("next build or next dev"));
        for marker in [
            "BUILD_ID",
            "routes-manifest.json",
            "required-server-files.json",
        ] {
            assert_eq!(decide(), None, "before {marker}");
            fs::write(output.join(marker), "").unwrap();
        }
        assert_eq!(decide(), expected);

        // `next dev` alone.
        fs::remove_file(output.join("BUILD_ID")).unwrap();
        fs::create_dir_all(output.join("dev/server")).unwrap();
        assert_eq!(decide(), None);
        fs::write(output.join("dev/build-manifest.json"), "{}").unwrap();
        assert_eq!(decide(), expected);

        fs::write(&manifest, r#"{"dependencies":{"next-auth":"^5"}}"#).unwrap();
        assert_eq!(decide(), None);
        fs::write(&manifest, next).unwrap();

        // A deployment: its directories are empty or hold what the pages read.
        fs::remove_file(&layout).unwrap();
        fs::create_dir_all(root.join("app/blog/posts")).unwrap();
        fs::create_dir(root.join("pages")).unwrap();
        assert_eq!(decide(), None);
        fs::write(root.join("app/blog/posts/page.mdx"), "").unwrap();
        fs::write(root.join("app/blog/posts/data.js"), "").unwrap();
        fs::write(root.join("pages/about.mdx"), "").unwrap();
        assert_eq!(decide(), None);
        fs::write(root.join("pages/index.jsx"), "").unwrap();
        assert_eq!(decide(), expected);
    }

    #[test]
    fn next_matches_only_the_webpack_cache_without_a_direct_dependency() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let parent = root.join(".next/cache");
        let output = parent.join("webpack");
        fs::create_dir_all(output.join("client-production")).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        fs::write(root.join("next.config.ts"), "").unwrap();
        fs::write(output.join("client-production/index.pack"), "").unwrap();
        assert_eq!(crate::rules::recognize(&output, &parent).unwrap(), None);
        fs::write(root.join(".next/BUILD_ID"), "example").unwrap();
        assert_eq!(
            crate::rules::recognize(&output, &parent)
                .unwrap()
                .map(|found| found.rule),
            Some(Match::build("rerun the Next.js webpack build"))
        );
        assert_eq!(
            crate::rules::recognize(&root.join(".next"), root).unwrap(),
            None
        );
        assert_eq!(
            crate::rules::recognize(&parent, &root.join(".next")).unwrap(),
            None
        );
    }
}
