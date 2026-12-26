//! `node_modules`, as npm, Yarn, pnpm, Bun, Deno and Rush installed it.
//!
//! Whatever restores it must bring back all of it: a lockfile and the state file that its
//! package manager left, or a list that names every package.
use super::node::is_path;
use crate::protection::Protection;
use crate::rules::{
    Context, Last, Match, all, any, directory, file, holds_only, layout, owner, read_json,
    read_text, remote,
};
use rayon::prelude::*;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap, HashSet, hash_map::Entry},
    fs, io,
    path::{MAIN_SEPARATOR, Path},
    time::{Duration, SystemTime},
};

pub(crate) const STATE_LIMIT: u64 = 32 * 1024 * 1024;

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

/// Matches the packages that a project, a workspace member or Rush installed.
pub(crate) fn recognize(ctx: &Context<'_>) -> crate::Result<Option<Match>> {
    let (parent, output) = (ctx.parent, ctx.output);
    if ctx.name == "temp"
        && ctx
            .project(&["common"])
            .is_some_and(|project| rush_installed(project, output))
    {
        return Ok(Some(install(RUSH, &output.join("node_modules"))));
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
    let seen = unpacked(project, output, packages, written)?;
    let kept = |(path, package): (&String, &Value)| {
        let elsewhere = match package["resolved"].as_str() {
            // The archive may lie in an output, and go with it.
            Some(url) => !url.starts_with("file:"),
            // Put there by hand, unless it is the project's own or bundled in a package.
            None => path.matches("node_modules/").count() != 1,
        };
        elsewhere && seen.contains(path)
    };
    let manifest = read_json(&project.join("package.json"), 1024 * 1024)?;
    (packages.iter().all(kept) && leads_to_all(&manifest, packages)).then_some(())
}

type Packages = serde_json::Map<String, Value>;

/// The paths of what lies in `output`, or in a package that it links to, if all of that
/// is in `packages` and not newer than `written`.
fn unpacked(
    project: &Path,
    output: &Path,
    packages: &Packages,
    written: SystemTime,
) -> Option<HashSet<String>> {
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
    Some(seen)
}

/// Whether npm needs each of `packages` for `manifest`, a workspace or a link of it, or
/// for another that it needs.
fn leads_to_all(manifest: &Value, packages: &Packages) -> bool {
    let (mut asked, mut rest) = (vec![("", manifest)], HashMap::new());
    for (path, package) in packages {
        // npm links the workspaces without being asked.
        let target = package["resolved"]
            .as_str()
            .filter(|_| package["link"] == true);
        if target.is_some_and(|dir| is_workspace(manifest, dir)) || !path.contains("node_modules/")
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
    rest.is_empty()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::tests::matched;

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
            let found = matched(&output, &project).unwrap();
            assert_eq!(found.protection, expected, "{project:?}");
        }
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
        let protection = || matched(&output, root).unwrap().protection;
        assert_eq!(protection(), None);
        fs::create_dir_all(output.join(".pnpm_patches/is-odd@3.0.1")).unwrap();
        assert_eq!(protection(), Some(Protection::UnexpectedEntry));
        fs::rename(output.join(".pnpm_patches"), output.join(".evalite")).unwrap();
        assert_eq!(protection(), Some(Protection::LocalData));
    }
}
