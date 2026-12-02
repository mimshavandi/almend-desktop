//! Each add-on's own database in the app (`Host::db`, #600), on `dn_addons::db`.
//!
//! - **Where:** `<data folder>/addons/<add-on id>/db.sqlite`, in an owner-only folder,
//!   encrypted with its own key in the system keychain. It's never synced.
//! - **Opened lazily** on the add-on's first database call, with its `Plugin::migrations`,
//!   and kept open for the app's life.
//! - **Removal (ADR-0022):** [`remove_by_origin`] and [`present`] are the add-on part of
//!   `crate::origins::FILE_REMOVERS` and `FILE_PRESENT`. They open every add-on database on
//!   disk, in this build or not, without its migrations. A database whose key is missing
//!   is an error, so the removal is retried, never skipped. [`remove_origin`] removes one
//!   add-on's content of one service when its grant is taken away.
//! - **Deleted** only by "Delete all local data" ([`delete_every`]): the file first, then
//!   its key. An add-on that leaves the build keeps its database.

use crate::state::AppState;
use dn_addons::db::{self as adb, AddonDb};
use dn_core::origin::{OriginId, Origins, Removal, Stamp};
use dn_plugin_api::{Caller, PluginError, PluginId, Row, SqlValue};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

const FILE: &str = "db.sqlite";

/// The open databases, by add-on id.
#[derive(Default)]
pub struct Dbs {
    open: Mutex<HashMap<String, Arc<Mutex<AddonDb>>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The folder every add-on's database is in, or `None` for a state with no data folder.
fn root(state: &AppState) -> Option<PathBuf> {
    state.data_dir().map(|d| d.join("addons"))
}

fn path(state: &AppState, plugin: &PluginId) -> Result<PathBuf, PluginError> {
    root(state)
        .map(|r| r.join(plugin.as_str()).join(FILE))
        .ok_or_else(|| PluginError::unavailable("this copy of Almend keeps no data on disk"))
}

/// Creates `dir` readable by the owner only.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The add-on's open database, opened (and migrated) on first use. Blocking.
fn handle(state: &AppState, caller: &Caller) -> Result<Arc<Mutex<AddonDb>>, PluginError> {
    let id = caller.plugin_id.as_str();
    if let Some(h) = lock(&state.addons.dbs.open).get(id) {
        return Ok(Arc::clone(h));
    }
    let migrations = state
        .addons
        .migrations_of(&caller.plugin_id)
        .ok_or_else(|| PluginError::unavailable(format!("{} isn't running", caller.plugin_name)))?;
    let p = path(state, &caller.plugin_id)?;
    if let Some(dir) = p.parent() {
        private_dir(dir).map_err(|e| {
            PluginError::failed(format!("couldn't make the add-on's database folder: {e}"))
        })?;
    }
    let key = adb::load_or_create_key(
        &*state.keys.store,
        &caller.plugin_id,
        &caller.plugin_name,
        &p,
    )?;
    let db = Arc::new(Mutex::new(AddonDb::open(&p, &key, migrations)?));
    Ok(Arc::clone(
        lock(&state.addons.dbs.open)
            .entry(id.to_owned())
            .or_insert(db),
    ))
}

/// `Host::db().execute` for `caller`, in a run tainted with `taint`. Returns the origins the
/// statement read, also when it failed. Blocking.
pub fn execute(
    state: &AppState,
    caller: &Caller,
    sql: &str,
    params: &[SqlValue],
    taint: &Origins,
) -> (Result<u64, PluginError>, Origins) {
    match handle(state, caller) {
        Ok(h) => lock(&h).execute(sql, params, caller.access, taint),
        Err(e) => (Err(e), Origins::new()),
    }
}

/// `Host::db().query` for `caller`. Returns the origins the query read, also when it failed.
/// Blocking.
pub fn query(
    state: &AppState,
    caller: &Caller,
    sql: &str,
    params: &[SqlValue],
) -> (Result<Vec<Row>, PluginError>, Origins) {
    match handle(state, caller) {
        Ok(h) => lock(&h).query(sql, params),
        Err(e) => (Err(e), Origins::new()),
    }
}

/// Runs `f` on every add-on database on disk: the open one, or opened for the host. Every
/// failure is reported, after the others ran.
fn each<T>(
    state: &AppState,
    mut f: impl FnMut(&mut AddonDb) -> Result<T, PluginError>,
) -> Result<Vec<T>, String> {
    let Some(root) = root(state) else {
        return Ok(Vec::new());
    };
    let dirs = match std::fs::read_dir(&root) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("couldn't list the add-on databases: {e}")),
    };
    let (mut out, mut failed) = (Vec::new(), Vec::new());
    for d in dirs {
        let d = match d {
            Ok(d) => d,
            Err(e) => {
                failed.push(e.to_string());
                continue;
            }
        };
        let name = d.file_name().to_string_lossy().into_owned();
        if !d.path().join(FILE).exists() {
            continue;
        }
        match with_db(state, &name, &mut f) {
            Ok(v) => out.push(v),
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    if failed.is_empty() {
        Ok(out)
    } else {
        Err(failed.join("; "))
    }
}

/// `f` on add-on `name`'s database: the open one, or opened for the host.
fn with_db<T>(
    state: &AppState,
    name: &str,
    f: &mut impl FnMut(&mut AddonDb) -> Result<T, PluginError>,
) -> Result<T, String> {
    let open = lock(&state.addons.dbs.open).get(name).cloned();
    if let Some(h) = open {
        return f(&mut lock(&h)).map_err(|e| e.message);
    }
    let plugin = PluginId::new(name).map_err(|e| e.message)?;
    let p = path(state, &plugin).map_err(|e| e.message)?;
    let key = adb::existing_key(&*state.keys.store, &plugin)?;
    let mut db = AddonDb::open_for_host(&p, &key).map_err(|e| e.message)?;
    f(&mut db).map_err(|e| e.message)
}

/// `crate::origins::FILE_REMOVERS`: every add-on database's rows that `removal` covers.
pub fn remove_by_origin(state: &AppState, removal: &Removal) -> Result<usize, String> {
    Ok(each(state, |db| db.remove_by_origin(removal))?
        .into_iter()
        .sum())
}

/// `crate::origins::FILE_PRESENT`: the origins in every add-on database.
pub fn present(state: &AppState) -> Result<Vec<(OriginId, Stamp)>, String> {
    let mut all = Origins::new();
    for found in each(state, |db| db.origins_present())? {
        for (id, s) in found {
            all.add(id, s);
        }
    }
    Ok(all.iter().map(|(id, s)| (id.clone(), *s)).collect())
}

/// Removes `plugin`'s rows with content from `origin`, after its grant for it was taken
/// away. No database is nothing to remove. Blocking.
pub fn remove_origin(
    state: &AppState,
    plugin: &PluginId,
    origin: &OriginId,
) -> Result<usize, String> {
    let p = path(state, plugin).map_err(|e| e.message)?;
    if !p.exists() {
        return Ok(0);
    }
    with_db(state, plugin.as_str(), &mut |db| db.remove_origin(origin))
}

/// "Delete all local data": every add-on database, file first and then its key, known to
/// this build or not. Returns what couldn't be deleted, in the person's words. Blocking.
pub fn delete_every(state: &AppState) -> Vec<String> {
    lock(&state.addons.dbs.open).clear();
    let Some(root) = root(state) else {
        return Vec::new();
    };
    let dirs = match std::fs::read_dir(&root) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            tracing::warn!("couldn't list the add-on databases: {e}");
            return vec!["add-on databases".into()];
        }
    };
    let mut failed = Vec::new();
    for d in dirs.flatten() {
        let name = d.file_name().to_string_lossy().into_owned();
        if let Err(e) = adb::delete_files(&d.path().join(FILE)) {
            tracing::warn!("couldn't delete the database of add-on {name}: {e}");
            failed.push(format!("{name}'s database"));
            continue;
        }
        if let Ok(plugin) = PluginId::new(&name)
            && let Err(e) = adb::delete_key(&*state.keys.store, &plugin)
        {
            tracing::warn!("couldn't delete the database key of add-on {name}: {e}");
            failed.push(format!("{name}'s database key in the system keychain"));
        }
        let _ = std::fs::remove_dir(d.path());
    }
    failed
}
