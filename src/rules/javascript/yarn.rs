//! Packages that Yarn 2 and later keep in the project's `.yarn`.
use crate::{
    fs::list::list,
    protection::Protection,
    rules::{Context, Match, read_json, read_text},
};
use sha2::{Digest, Sha512};
use std::{collections::HashMap, path::Path};

const LOCK_LIMIT: u64 = 32 * 1024 * 1024;

/// Yarn shortens every hash in a file name to this.
const HASH: usize = 10;

/// Matches `.yarn/cache` and `.yarn/unplugged` if `yarn.lock` accounts for each entry.
pub(crate) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let cache = ctx.name == "cache";
    if !cache && ctx.name != "unplugged" {
        return None;
    }
    let project = ctx.project(&[".yarn"])?;
    let lock = read_text(&project.join("yarn.lock"), LOCK_LIMIT)?;
    let cache_key = lock.lines().find_map(|line| field(line, "cacheKey"))?;
    let locked = locked(&lock);
    let known = |name: &str| {
        if !cache {
            let hash = name.rsplit_once('-').map(|(_, hash)| hash);
            return hash.is_some_and(|hash| locked.contains_key(hash));
        }
        let Some((package, content)) = name
            .strip_suffix(".zip")
            .and_then(|name| name.rsplit_once('-'))
        else {
            return name == ".gitignore";
        };
        let hash = package.rsplit_once('-').map(|(_, hash)| hash);
        // Packages for one platform have no checksum.
        let checksum = hash.and_then(|hash| locked.get(hash));
        checksum.is_some_and(|checksum| [checksum, cache_key].contains(&content))
    };
    let entries = list(ctx.output).ok()?;
    let foreign = |name: Option<&str>| !name.is_some_and(known);
    let keep = entries.iter().any(|entry| foreign(entry.name.to_str()))
        || !cache && unplugged_by_hand(project);
    let install = Match::cache("yarn install --immutable");
    (!entries.is_empty()).then(|| install.protected_if(keep, Protection::UnexpectedEntry))
}

/// The locator hash of each package in `lock` with the start of its checksum, if any.
fn locked(lock: &str) -> HashMap<String, &str> {
    let mut packages = HashMap::new();
    let mut last = None;
    for line in lock.lines() {
        if let Some(resolution) = field(line, "resolution") {
            last = locator_hash(resolution);
            packages.extend(last.clone().map(|hash| (hash, "")));
        } else if let Some(checksum) = field(line, "checksum")
            && let Some(hash) = last.take()
        {
            let checksum = checksum.rsplit('/').next().unwrap_or_default();
            packages.insert(hash, checksum.get(..HASH).unwrap_or_default());
        }
    }
    packages
}

/// The value of `line` if its key is `key`.
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let value = line.trim_start().strip_prefix(key)?.strip_prefix(": ")?;
    Some(value.trim_matches('"'))
}

/// Hashes `@SCOPE/NAME@REFERENCE` as Yarn's `makeLocator` does.
fn locator_hash(resolution: &str) -> Option<String> {
    let (name, reference) = resolution.split_at(resolution.get(1..)?.find('@')? + 1);
    let hash = |text: String| -> String {
        let digest = Sha512::digest(text);
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    };
    let ident = hash(name.trim_start_matches('@').replace('/', ""));
    let mut locator = hash(format!("{ident}{}", &reference[1..]));
    locator.truncate(HASH);
    Some(locator)
}

/// Whether the project asks for a package to edit in place, as `yarn unplug` does.
fn unplugged_by_hand(project: &Path) -> bool {
    read_json(&project.join("package.json"), 1024 * 1024).is_none_or(|manifest| {
        let packages = manifest["dependenciesMeta"].as_object();
        packages.is_some_and(|packages| packages.values().any(|meta| meta["unplugged"] == true))
    })
}
