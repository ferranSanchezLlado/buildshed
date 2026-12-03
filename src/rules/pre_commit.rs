//! Recognize completed hook environments beneath an explicitly project-local pre-commit store.

use super::{Context, Match, file};
use crate::file_io::read_regular;
use rusqlite::{Connection, OpenFlags};
use std::{env, path::Path};

pub(super) const MANIFESTS: &[&str] = &[".pre-commit-config.yaml"];

// pre_commit.lang_base.environment_dir appends "-{language_version}" to
// each language's ENVIRONMENT_DIR. Docker only records state on disk.
const ENVIRONMENT_PREFIXES: &[&str] = &[
    "conda",
    "coursier",
    "dartenv",
    "dotnetenv",
    "golangenv",
    "hs_env",
    "juliaenv",
    "lua_env",
    "node_env",
    "perl_env",
    "py_env",
    "rbenv",
    "renv",
    "rustenv",
    "swift_env",
];

pub(super) fn recognize(ctx: &Context<'_>) -> Option<Match> {
    let (language_dir, version) = ctx.name.split_once('-')?;
    if version.is_empty()
        || !ENVIRONMENT_PREFIXES.contains(&language_dir)
        || !ctx.parent.file_name()?.to_str()?.starts_with("repo")
    {
        return None;
    }

    let store = ctx.parent.parent()?;
    if store == ctx.scope || !store.starts_with(ctx.scope) || !file(store, "db.db") {
        return None;
    }
    // pre_commit.store._get_default_directory: an empty setting acts as unset.
    let configured = match env::var_os("PRE_COMMIT_HOME").filter(|value| !value.is_empty()) {
        Some(path) => path.into(),
        None => Path::new(&env::var_os("XDG_CACHE_HOME").filter(|value| !value.is_empty())?)
            .join("pre-commit"),
    };
    if configured.canonicalize().ok()?.as_path() != store
        || env::home_dir()
            .and_then(|home| home.join(".cache/pre-commit").canonicalize().ok())
            .is_some_and(|default| store.starts_with(default))
    {
        return None;
    }

    let project = store
        .ancestors()
        .skip(1)
        .take_while(|ancestor| ancestor.starts_with(ctx.scope))
        .find(|ancestor| file(ancestor, MANIFESTS[0]))?;
    if !completed_install(ctx.output) || !registered(store, ctx.parent, &project.join(MANIFESTS[0]))
    {
        return None;
    }

    Some(Match::cache("pre-commit install-hooks"))
}

fn completed_install(output: &Path) -> bool {
    // pre_commit.repository writes this JSON atomically after installation.
    // The v2 flag alone is an empty file; v1 carries the generated state,
    // and is also sufficient evidence for older versions.
    let Some(bytes) = read_regular(&output.join(".install_state_v1"), 64 * 1024) else {
        return false;
    };
    serde_json::from_slice::<serde_json::Value>(&bytes).is_ok_and(|state| {
        state
            .get("additional_dependencies")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|deps| deps.iter().all(serde_json::Value::is_string))
    })
}

fn registered(store: &Path, repository: &Path, config: &Path) -> bool {
    let (Some(repository), Some(config)) = (repository.to_str(), config.to_str()) else {
        return false;
    };
    let path = store.join("db.db");
    // pre-commit registrations are small; leave unusual databases alone.
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024 * 1024)
        || ["db.db-wal", "db.db-shm", "db.db-journal"]
            .iter()
            .any(|name| crate::file_io::present(&store.join(name)).unwrap_or(true))
    {
        return false;
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let Ok(db) = Connection::open_with_flags(path, flags) else {
        return false;
    };
    // A view with the same name is not pre-commit's registration table.
    if db.query_row("SELECT COUNT(*) FROM pragma_table_list WHERE schema='main' AND type='table' AND name IN ('repos','configs')",
        [], |row| row.get::<_, i64>(0)).ok() != Some(2) {return false;}
    // The SQLite store keys repository clones and local hook templates by
    // absolute path. Its config table also lets us reject a shared store.
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM repos WHERE path IN (?1, ?2))
             AND (SELECT COUNT(*) FROM configs) = 1
             AND EXISTS(SELECT 1 FROM configs WHERE path IN (?3, ?4))",
        [
            repository,
            pre_commit_path(repository).as_ref(),
            config,
            pre_commit_path(config).as_ref(),
        ],
        |row| row.get::<_, bool>(0),
    )
    .unwrap_or(false)
}

fn pre_commit_path(path: &str) -> std::borrow::Cow<'_, str> {
    // std::fs::canonicalize uses verbatim Win32 paths; Python's realpath
    // normally returns the ordinary drive or UNC spelling.
    #[cfg(windows)]
    {
        if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{unc}").into();
        }
        if let Some(drive) = path.strip_prefix(r"\\?\") {
            return drive.into();
        }
    }
    path.into()
}
