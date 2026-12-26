//! Each add-on's own database in the app (`Host::db`, #600), on `dn_addons::db`.
//!
//! - **Where:** `<data folder>/addons/<add-on id>/db.sqlite`, in an owner-only folder,
//!   encrypted with its own key in the system keychain. It's never synced.
//! - **Opened lazily** on the add-on's first database call, with its `Plugin::migrations`,
//!   and kept open for the app's life.
//! - **A write checks the run's grants under the database's lock** ([`execute`]'s
//!   `allowed`), so a grant taken away meanwhile can't let a write in after its removal ran.
//! - **Removal (ADR-0022):** [`remove_by_origin`] and [`present`] are the add-on part of
//!   `crate::origins::FILE_REMOVERS` and `FILE_PRESENT`. They open every add-on database on
//!   disk, in this build or not, without its migrations. One database that can't be opened
//!   (its key is missing, say) is reported, and the others are still covered.
//! - **An add-on's content of one service** goes when its grant is taken away or the add-on
//!   leaves the build. That's recorded as pending in the same transaction
//!   (`store::add_pending_removal`) and done by [`retry_pending`]: right after, at every
//!   start, in the hourly sweep, and before the add-on's database is used again. The record
//!   is cleared only once the rows are gone.
//! - **Deleted** only by "Delete all local data" ([`delete_every`]): the file first, then
//!   its key. Until the app restarts, nothing opens an add-on database again. An add-on
//!   that leaves the build keeps its database.

use crate::state::AppState;
use dn_addons::db::{self as adb, AddonDb};
use dn_addons::store;
use dn_core::origin::{OriginId, Origins, Removal, Stamp};
use dn_plugin_api::{Caller, PluginError, PluginId, Row, SqlValue};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

const FILE: &str = "db.sqlite";

/// The open databases, by add-on id.
///
/// **Lock order:** an add-on database's lock may be held while the main database's lock is
/// taken (a write checks its grants under its database's lock), never the other way round.
/// Code holding `AppState::db()` releases it before it reaches an add-on database
/// (`remove_origin`, the file removers, `delete_every`). Holding the main lock for a whole
/// add-on statement instead would block every other use of the app's database for as long
/// as the statement runs.
#[derive(Default)]
pub struct Dbs {
    open: Mutex<HashMap<String, Arc<Mutex<AddonDb>>>>,
    /// "Delete all local data" ran: no add-on database opens again until the app restarts.
    deleted: AtomicBool,
    /// Held while a database is made or opened for the first time, and by "Delete all" while it
    /// sets `deleted`: a call that has passed the check can't make the file after the
    /// deletion has swept, because the deletion waits for it and then removes what it made.
    opening: Mutex<()>,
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

/// The add-on's open database, opened (and migrated) on first use, after any removal still
/// pending for it. Blocking.
fn handle(state: &AppState, caller: &Caller) -> Result<Arc<Mutex<AddonDb>>, PluginError> {
    let dbs = &state.addons.dbs;
    if dbs.deleted.load(Ordering::SeqCst) {
        return Err(PluginError::unavailable(format!(
            "{}'s data was deleted; it starts again when Almend restarts",
            caller.plugin_name
        )));
    }
    let id = caller.plugin_id.as_str();
    if let Some(h) = lock(&dbs.open).get(id) {
        return Ok(Arc::clone(h));
    }
    let _opening = lock(&dbs.opening);
    // Looked at again under the lock: "Delete all" may have run, or another call opened it.
    if dbs.deleted.load(Ordering::SeqCst) {
        return Err(PluginError::unavailable(format!(
            "{}'s data was deleted; it starts again when Almend restarts",
            caller.plugin_name
        )));
    }
    if let Some(h) = lock(&dbs.open).get(id) {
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
    let mut db = AddonDb::open(&p, &key, migrations)?;
    // What it may no longer read goes before it can read anything.
    pending_for(state, &caller.plugin_id, &mut db).map_err(PluginError::unavailable)?;
    let db = Arc::new(Mutex::new(db));
    Ok(Arc::clone(
        lock(&dbs.open).entry(id.to_owned()).or_insert(db),
    ))
}

/// `Host::db().execute` for `caller`, in a run tainted with `taint`. `allowed` runs under the
/// database's lock, right before the statement: the run's grants and its services, checked
/// where a removal can't slip in between. Returns the origins the statement read, also when
/// it failed. Blocking.
pub fn execute(
    state: &AppState,
    caller: &Caller,
    sql: &str,
    params: &[SqlValue],
    taint: &Origins,
    allowed: impl FnOnce() -> Result<(), PluginError>,
) -> (Result<u64, PluginError>, Origins) {
    let h = match handle(state, caller) {
        Ok(h) => h,
        Err(e) => return (Err(e), Origins::new()),
    };
    let mut db = lock(&h);
    if let Err(e) = allowed() {
        return (Err(e), Origins::new());
    }
    db.execute(sql, params, caller.access, taint)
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

/// Runs `f` on every add-on database on disk: the open one, or opened for the host. Returns
/// what each one gave and the failures, each named by its add-on; one failure doesn't stop
/// the others.
fn each<T>(
    state: &AppState,
    mut f: impl FnMut(&mut AddonDb) -> Result<T, PluginError>,
) -> (Vec<T>, Vec<String>) {
    let (mut out, mut failed) = (Vec::new(), Vec::new());
    let Some(root) = root(state) else {
        return (out, failed);
    };
    let dirs = match std::fs::read_dir(&root) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (out, failed),
        Err(e) => {
            failed.push(format!("couldn't list the add-on databases: {e}"));
            return (out, failed);
        }
    };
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
    (out, failed)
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
    // The lock "Delete all" takes to set `deleted` is held for the whole call: without it a
    // sweep that read the key before the deletion could open the file after it was removed,
    // and make an empty one that nothing reports.
    // `f` runs under it, so it must never reach `handle` (it takes the same lock): the sweeps' closures only use the `AddonDb` they are given.
    let _opening = lock(&state.addons.dbs.opening);
    if state.addons.dbs.deleted.load(Ordering::SeqCst) {
        return Err("the add-on's data was deleted; it starts again when Almend restarts".into());
    }
    let p = path(state, &plugin).map_err(|e| e.message)?;
    let key = adb::existing_key(&*state.keys.store, &plugin)?;
    let mut db = AddonDb::open_for_host(&p, &key).map_err(|e| e.message)?;
    f(&mut db).map_err(|e| e.message)
}

/// `crate::origins::FILE_REMOVERS`: every add-on database's rows that `removal` covers. A
/// database it couldn't reach makes this an error, so the removal runs again later.
pub fn remove_by_origin(state: &AppState, removal: &Removal) -> Result<usize, String> {
    let (done, failed) = each(state, |db| db.remove_by_origin(removal));
    if failed.is_empty() {
        Ok(done.into_iter().sum())
    } else {
        Err(failed.join("; "))
    }
}

/// `crate::origins::FILE_PRESENT`: the origins in every add-on database the sweep can reach.
/// It first retries the removals still pending. A database it can't open is logged and
/// left out, so the sweep still covers the others.
pub fn present(state: &AppState) -> Result<Vec<(OriginId, Stamp)>, String> {
    retry_pending(state);
    let (found, failed) = each(state, |db| db.origins_present());
    for e in failed {
        tracing::warn!("couldn't list an add-on database's origins, tried again next sweep: {e}");
    }
    let mut all = Origins::new();
    for (id, s) in found.into_iter().flatten() {
        all.add(id, s);
    }
    Ok(all.iter().map(|(id, s)| (id.clone(), *s)).collect())
}

/// Does `plugin`'s pending removals on its open `db`.
fn pending_for(state: &AppState, plugin: &PluginId, db: &mut AddonDb) -> Result<(), String> {
    let conn = state.db().map_err(|e| e.message)?;
    for (p, origin) in store::pending_removals(&conn)? {
        if p == *plugin {
            db.remove_origin(&origin).map_err(|e| e.message)?;
            store::clear_pending_removal(&conn, &p, &origin).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Does every pending removal it can: each add-on's rows of a service it may no longer read
/// (`store::add_pending_removal`). One that fails stays pending and is logged. Blocking.
pub fn retry_pending(state: &AppState) {
    let pending = match state
        .db()
        .map_err(|e| e.message)
        .and_then(|c| store::pending_removals(&c))
    {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("couldn't read the pending add-on removals: {e}");
            return;
        }
    };
    for (plugin, origin) in pending {
        if let Err(e) = remove_origin(state, &plugin, &origin) {
            tracing::warn!("couldn't remove what add-on {plugin} kept from {origin} yet: {e}");
        }
    }
}

/// Removes `plugin`'s rows with content from `origin` and clears its pending record. No
/// database is nothing to remove. Blocking.
pub fn remove_origin(
    state: &AppState,
    plugin: &PluginId,
    origin: &OriginId,
) -> Result<usize, String> {
    let p = path(state, plugin).map_err(|e| e.message)?;
    let n = if p.exists() {
        with_db(state, plugin.as_str(), &mut |db| db.remove_origin(origin))?
    } else {
        0
    };
    let conn = state.db().map_err(|e| e.message)?;
    store::clear_pending_removal(&conn, plugin, origin).map_err(|e| e.to_string())?;
    Ok(n)
}

/// "Delete all local data": every add-on database, file first and then its key, known to
/// this build or not. None opens again until the app restarts. Returns what couldn't be
/// deleted, in the person's words. Blocking.
pub fn delete_every(state: &AppState) -> Vec<String> {
    let dbs = &state.addons.dbs;
    // Waits for a database being opened, whose file is then removed below.
    {
        let _opening = lock(&dbs.opening);
        dbs.deleted.store(true, Ordering::SeqCst);
    }
    // Waits for a statement still running on an open database, then closes them all.
    let open: Vec<_> = lock(&dbs.open).drain().map(|(_, h)| h).collect();
    for h in open {
        drop(lock(&h));
    }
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

/// Holds the lock a first open takes (tests).
#[cfg(test)]
pub(crate) fn hold_opening(state: &AppState) -> MutexGuard<'_, ()> {
    lock(&state.addons.dbs.opening)
}

/// Marks the databases deleted, as "Delete all" does before it removes the files (tests).
#[cfg(test)]
pub(crate) fn mark_deleted(state: &AppState) {
    state.addons.dbs.deleted.store(true, Ordering::SeqCst);
}

/// Closes every open add-on database, as a restart would (tests).
#[cfg(test)]
pub(crate) fn close_all(state: &AppState) {
    lock(&state.addons.dbs.open).clear();
}
