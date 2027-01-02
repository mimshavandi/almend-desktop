//! Almend Desktop shell (ADR-0002, T-SHELL-01..03). The Rust side owns all state and
//! logic; the web UI in `ui/` only renders and calls the typed commands in [`commands`].

// build.rs only sets `fake_model` for debug builds; make that impossible to undo by accident.
#[cfg(all(fake_model, not(debug_assertions)))]
compile_error!("the dev fake model must never be in a release build");

pub mod activity_export;
pub mod addons;
pub mod agent;
pub mod artifact_bridge;
pub mod artifact_child;
pub mod artifact_export;
pub mod artifact_files;
pub mod artifact_library;
pub mod artifact_model;
pub mod artifact_net;
pub mod artifacts;
pub mod blocks;
pub mod chat;
pub mod chat_export;
pub mod chat_files;
#[cfg(test)]
mod chat_invariants;
pub mod chat_profile;
pub mod chat_search;
pub mod chat_thinking;
pub mod citations;
pub mod commands;
pub mod connect;
pub mod data_key;
pub mod data_tools;
#[cfg(test)]
mod db_measure;
pub mod deeplink;
pub mod definitions;
pub mod denylist;
pub mod disk_encryption;
pub mod distribution;
pub mod docs_reader;
pub use dn_ipc as error;
pub mod export_file;
#[cfg(any(fake_model, test))]
pub mod fake;
pub mod file_drop;
pub mod file_out;
#[cfg(not(feature = "commercial"))]
mod free_build;
pub mod hidden_models;
pub mod hub;
pub mod knowledge;
pub mod links;
pub mod local;
pub mod log_file;
pub mod mcp;
pub mod memory;
pub mod memory_map;
pub mod memory_suggest;
pub mod menu;
pub mod message_search;
pub mod model_check;
pub mod models;
#[cfg(feature = "commercial")]
pub use almend_desktop_node::{
    node, node_activity, node_activity_run, node_addons, node_connect, node_pair, node_role,
    node_run, node_sync,
};
#[cfg(feature = "commercial")]
pub mod node_commands;
#[cfg(not(feature = "commercial"))]
pub use free_build::node_commands;
#[cfg(feature = "commercial")]
pub mod node_host;
#[cfg(not(feature = "commercial"))]
pub use free_build::node_host;
pub mod old_install;
pub mod origins;
pub mod performance;
pub mod projects;
pub mod recall;
pub mod recovery_key;
pub mod remote;
pub mod removed;
pub mod runs;
pub mod sandbox;
pub mod sandbox_permission;
pub mod search_suggestions;
pub mod secrets;
pub mod settings;
pub mod skill_import;
pub mod skills;
pub mod start;
pub mod state;
pub mod stop_everything;
pub mod support;
pub mod titlebar;
pub mod tool_labels;
pub mod tool_probe;
pub mod tool_review;
pub mod updates;
pub mod voice;
pub mod window_fit;
pub mod window_state;

use std::path::PathBuf;

/// Where the app keeps its database. `ALMEND_DATA_DIR` overrides the per-OS default
/// (useful for a throwaway profile while developing). In tests there is no default: the
/// person's real data folder is never used (#448).
pub fn data_dir() -> Option<PathBuf> {
    let set = std::env::var_os("ALMEND_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    if cfg!(test) {
        return set;
    }
    set.or_else(|| dn_store::paths::app_data_dir(dn_store::paths::APP_ID))
}

/// `DEMIOS_DATA_DIR` was renamed to `ALMEND_DATA_DIR` with no fallback. Someone who still sets
/// only the old name would otherwise open the default folder and see none of their data, so the
/// app refuses to start and says what to rename (#859).
pub fn refuse_old_data_dir_name(
    old: Option<std::ffi::OsString>,
    new: Option<std::ffi::OsString>,
) -> Result<(), String> {
    let old = old.filter(|v| !v.is_empty());
    let new = new.filter(|v| !v.is_empty());
    match (old, new) {
        (Some(path), None) => Err(format!(
            "DEMIOS_DATA_DIR is no longer read. Rename it to ALMEND_DATA_DIR to keep using {}.",
            PathBuf::from(path).display()
        )),
        _ => Ok(()),
    }
}

/// [`refuse_old_data_dir_name`] on this process's environment. Tests skip it: they set no
/// variables of their own and never touch the person's real folder.
pub fn check_data_dir_variable() -> Result<(), String> {
    if cfg!(test) {
        return Ok(());
    }
    refuse_old_data_dir_name(
        std::env::var_os("DEMIOS_DATA_DIR"),
        std::env::var_os("ALMEND_DATA_DIR"),
    )
}

/// Whether the app window may load `url`: only the app's own origin (and the Vite dev
/// server in debug builds). Links in model output never navigate the window.
pub fn allowed_navigation(url: &tauri::Url) -> bool {
    let host = url.host_str().unwrap_or("");
    match url.scheme() {
        // macOS / Linux custom protocol.
        "tauri" => host == "localhost",
        // Windows serves the app from http(s)://tauri.localhost.
        "http" | "https" if host == "tauri.localhost" => true,
        // The artifact frame shell (T-ART-06): WebKitGTK and WebView2 also ask about sub-frame
        // navigations. Only the shell's own document; should the main window ever land there,
        // the shell removes the IPC globals and refuses to run (it renders only for a parent).
        "artifact" => host == "localhost" && artifacts::is_frame_path(url.path()),
        "http" if host == "artifact.localhost" => artifacts::is_frame_path(url.path()),
        "http" if cfg!(debug_assertions) => {
            (host == "localhost" || host == "127.0.0.1") && url.port() == Some(1420)
        }
        _ => false,
    }
}

fn navigation_guard<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("navigation-guard")
        .on_navigation(|webview, url| {
            let ok = if webview.label() == artifact_child::LABEL {
                artifact_child::allowed_navigation(url)
            } else {
                allowed_navigation(url)
            };
            if !ok {
                // Not the address: any part of it, the host too, can carry what an artifact
                // read (ADR-0022 §5).
                tracing::warn!("blocked an external address ({})", url.scheme());
            }
            ok
        })
        .build()
}

/// Routes `almend://` links from the OS to the add-model confirmation screen, as data
/// (`deeplink::AddLinks::receive` parses them; nothing downloads from a link).
fn install_add_links(app: &tauri::AppHandle, state: &std::sync::Arc<state::AppState>) {
    use tauri_plugin_deep_link::DeepLinkExt;
    // Installers (.app, MSI/NSIS, .deb/.rpm, Flatpak) register the scheme. Only dev builds and
    // an AppImage (no installer) register it at run time, so a packaged release never
    // rewrites a .desktop file or the registry on each launch.
    #[cfg(any(target_os = "linux", windows))]
    if register_scheme_at_runtime(
        cfg!(debug_assertions),
        std::env::var_os("APPIMAGE").is_some(),
    ) && let Err(e) = app.deep_link().register_all()
    {
        tracing::warn!("could not register almend:// links: {e}");
    }
    let receive = {
        let state = std::sync::Arc::clone(state);
        move |url: &str| {
            if let Err(why) = state.add_links.receive(url) {
                tracing::warn!("ignored an almend:// link: {why:?}");
            }
        }
    };
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        for u in urls {
            receive(u.as_str());
        }
    }
    app.deep_link().on_open_url(move |ev| {
        for u in ev.urls() {
            receive(u.as_str());
        }
    });
}

/// The start, on its own thread: opens the database (saying so when that is the one-time
/// encryption), then finishes the setup on the main thread and tells the window. A panic on
/// either thread is a failed start too: the window is there to say so, never a process that
/// sits without one.
fn start_app(
    app: tauri::AppHandle,
    dir: std::path::PathBuf,
    skills: Option<std::path::PathBuf>,
    addons: Vec<std::sync::Arc<dyn dn_plugin_api::Plugin>>,
) {
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        open_and_finish(&app, &dir, skills, addons)
    }));
    if let Err(panic) = run {
        fail_start(&app, start::Failure::Open(panic_text(panic.as_ref())));
    }
}

/// What a panic said, for the details of a failed start.
fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    let said = panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned());
    format!(
        "the start stopped unexpectedly: {}",
        said.as_deref().unwrap_or("no reason given")
    )
}

/// The window opens (if it isn't yet) to say why the start can't finish, and the phase says it.
fn fail_start(app: &tauri::AppHandle, failure: start::Failure) {
    use tauri::Manager;
    tracing::error!("the app could not start: {}", failure.details());
    let app2 = app.clone();
    let shown = app.run_on_main_thread(move || {
        // The window is there to say why; without it the person sees nothing at all.
        if let Err(e) = window_state::open(&app2, None) {
            tracing::error!("could not open the window: {e}");
            no_window(&app2);
            return;
        }
        app2.state::<start::Start>().set(failure.phase());
    });
    if let Err(e) = shown {
        tracing::error!("could not tell the window: {e}");
        no_window(app);
    }
}

/// Nothing can say why the start failed: the process ends (the reason is in the log) rather
/// than stay running with no window, where it would hold the single-instance lock and a
/// second launch would hand over to it and show nothing.
fn no_window(app: &tauri::AppHandle) {
    app.exit(1);
}

fn open_and_finish(
    app: &tauri::AppHandle,
    dir: &std::path::Path,
    skills: Option<std::path::PathBuf>,
    addons: Vec<std::sync::Arc<dyn dn_plugin_api::Plugin>>,
) {
    use tauri::Manager;
    let on_encrypting = || {
        let app2 = app.clone();
        let shown = app.run_on_main_thread(move || {
            if let Err(e) = window_state::open(&app2, None) {
                tracing::error!("could not open the window: {e}");
            }
        });
        if let Err(e) = shown {
            tracing::error!("could not open the window: {e}");
        }
        app.state::<start::Start>().set(start::Phase::Encrypting);
    };
    // The first start after the app's id changed: what the earlier id kept is copied here
    // before anything opens it. A copy that can't be checked stops the start and says why; the
    // earlier data is never touched, and an empty folder never stands in for it.
    let (old_keys, new_keys) = (
        dn_secrets::KeyringStore::new(old_install::OLD_APP_ID),
        dn_secrets::KeyringStore::default(),
    );
    if let Some(places) = old_install::Places::here(dir)
        && let Err(e) = old_install::bring_over(&places, &old_keys, &new_keys)
    {
        fail_start(
            app,
            start::Failure::Open(format!(
                "could not bring over your data from the earlier version: {e}. Nothing was \
                 changed there. Free some disk space or fix the folder's permissions, then \
                 start Almend again."
            )),
        );
        return;
    }
    let opened = state::AppState::open_with(
        &dir.join(dn_store::paths::DB_FILE),
        skills.as_deref(),
        Some(std::sync::Arc::new(NativeLaunchApprover(app.clone()))),
        &on_encrypting,
    );
    let state = match opened {
        Ok(state) => state,
        Err(e) => {
            use data_key::{DataKeyError, OpenError};
            let said = format!(
                "could not open the local database in {}: {e}",
                dir.display()
            );
            fail_start(
                app,
                match &e {
                    OpenError::Key(DataKeyError::KeyMissing(_)) => start::Failure::KeyMissing(said),
                    OpenError::Key(DataKeyError::FolderUnreadable(_)) => {
                        start::Failure::Unreadable(said)
                    }
                    _ => start::Failure::Open(said),
                },
            );
            return;
        }
    };
    let app2 = app.clone();
    let run = app.run_on_main_thread(move || {
        // A panic here is on the main thread: it ends in the same window, not in a process
        // that stays without one.
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            finish_start(&app2, &state, addons)
        }));
        let failure = match done {
            Ok(Ok(())) => return,
            Ok(Err(e)) => format!("could not finish starting: {e}"),
            Err(panic) => panic_text(panic.as_ref()),
        };
        fail_start(&app2, start::Failure::Finish(failure));
    });
    if let Err(e) = run {
        fail_start(
            app,
            start::Failure::Finish(format!("could not finish starting: {e}")),
        );
    }
}

/// Everything after the database is open, on the main thread; the window then shows the app.
/// What can fail (the window, the menu) comes before anything that keeps running on its
/// own, so a start that fails here leaves no background work behind it.
fn finish_start(
    app: &tauri::AppHandle,
    state: &std::sync::Arc<state::AppState>,
    addons: Vec<std::sync::Arc<dyn dn_plugin_api::Plugin>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::Manager;
    // Provider models read a message's pictures from the chat's copies (#2053).
    state
        .models
        .set_images(std::sync::Arc::new(chat_files::Pictures(
            std::sync::Arc::downgrade(state),
        )));
    // The page's first commands need these, so they come before the window.
    app.manage(state.clone());
    app.manage(artifact_child::ChildState::default());
    // Create the window hidden (unless the start opened it already), fit it to the screen's
    // work area (or put it back where it was), then show it (#172, #195).
    window_state::open(app, Some(state))?;
    menu::install(app)?;
    install_add_links(app, state);
    // Dictation (ADR-0026 stage 1): speech models next to the chat models.
    let models_dir = state
        .models
        .local
        .as_ref()
        .map(|l| l.dir().to_path_buf())
        .unwrap_or_else(dn_models::download::default_models_dir);
    let voice = std::sync::Arc::new(voice::Voice::new(models_dir, voice::helper_path()));
    app.manage(voice.clone());
    // The keys that need the open database to be known, then what was brought over, said once
    // (after the data's own notice, which comes first when both are due).
    let mut notice = start::Notice::of(&state.protection, state.encrypted_now);
    if let Some(dir) = state.data_dir() {
        let later = state.bring_over_later_keys(dir);
        if let Err(e) = &later {
            tracing::warn!("could not bring over every key from the earlier version: {e}");
        }
        if notice.is_none()
            && let Some(r) = old_install::notice_report(dir, &later)
        {
            notice = Some(start::Notice::BroughtOver {
                data_files: r.data_files,
                model_files: r.model_files,
                keys: r.keys.len(),
                skipped: r.skipped,
            });
        }
    }
    // The recovery key's dialog opens by itself once, after the first encrypted start or the
    // migration. Remembering that is the page's convenience: a failure only means it may
    // open again.
    let offer_recovery = matches!(state.protection, data_key::Protection::Encrypted)
        && state
            .main_db_path()
            .is_some_and(|db| data_key::recovery_offer_due(&db));
    if offer_recovery
        && let Some(db) = state.main_db_path()
        && let Err(e) = data_key::mark_recovery_offered(&db)
    {
        tracing::warn!("couldn't remember that the recovery key was offered: {e}");
    }
    // From here on only work that keeps running on its own is started: everything that can
    // fail or panic is above, so a start that fails leaves nothing running behind its window.
    knowledge::start(state);
    if let Some(local) = state.models.local.as_ref() {
        local.on_ready(std::sync::Arc::new(|id| {
            if id == knowledge::DEFAULT_EMBED_MODEL {
                knowledge::model_ready();
            }
        }));
    }
    if let Err(e) = state
        .db()
        .map_err(|e| e.message)
        .and_then(|db| crate::node_host::versions_at_start(&db))
    {
        tracing::warn!("couldn't settle message versions: {e}");
    }
    node_host::start(state);
    addons::Addons::install(state, addons);
    // Only an optimisation: a settings error is logged and the app opens anyway.
    match state.settings() {
        Ok(s) => voice.prewarm(&s.voice),
        Err(err) => tracing::warn!("speech prewarm skipped: {}", err.message),
    }
    app.state::<start::Start>().set(start::Phase::Ready {
        notice,
        offer_recovery,
    });
    Ok(())
}

/// Whether the app registers `almend://` itself: dev builds, and an AppImage on Linux.
pub fn register_scheme_at_runtime(debug: bool, appimage: bool) -> bool {
    debug || (cfg!(target_os = "linux") && appimage)
}

/// Asks with a native dialog (outside the webview) before a local MCP server starts.
struct NativeLaunchApprover(tauri::AppHandle);

impl mcp::LaunchApprover for NativeLaunchApprover {
    fn ask(
        &self,
        request: mcp::LaunchRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>> {
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
        let (tx, rx) = tokio::sync::oneshot::channel();
        use tauri::Manager;
        let mut dialog = self.0.dialog().message(request.dialog_text());
        if let Some(w) = self.0.get_webview_window("main") {
            dialog = dialog.parent(&w);
        }
        dialog
            .title("Start a tool server?")
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Allow and start".into(),
                "Don't start".into(),
            ))
            .show(move |allowed| {
                let _ = tx.send(allowed);
            });
        Box::pin(async move { rx.await.unwrap_or(false) })
    }
}

pub fn run() {
    run_with_addons(Vec::new());
}

/// The app's log (ADR-0020 §8): warnings and the app's own notes on stderr, as before, plus
/// one line per finished model run (counts and timings, never content). Local only: nothing
/// is sent anywhere. `RUST_LOG` overrides the filter (e.g. `RUST_LOG=dn_agent=debug`).
fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new("warn,almend_desktop_lib=info,dn_agent=info")
    });
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    // The diagnostics lines also go to a file in the data folder (#2107). Without one,
    // stderr only, and the reason is the first line there.
    let file =
        data_dir().map(|d| log_file::RotatingFile::open(&log_file::dir(&d), log_file::MAX_BYTES));
    let (file, failed) = match file {
        Some(Ok(f)) => (Some(f), None),
        Some(Err(e)) => (None, Some(format!("the log file couldn't be opened: {e}"))),
        None => (
            None,
            Some("there is no data folder for the log file".to_string()),
        ),
    };
    let file_layer = file.map(|f| log_file::layer(log_file::start(f)));
    // Fails only when a subscriber is already set (e.g. by an embedding build): keep that one.
    // `RUST_LOG` filters stderr only; the file keeps its own allowlist.
    use tracing_subscriber::Layer;
    let _ = tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(filter),
        )
        .with(file_layer)
        .try_init();
    if let Some(why) = failed {
        tracing::warn!("{why}");
    }
}

/// [`run`] with add-ons (ADR-0013 §1): an add-on build's `main` passes its registry list.
/// The regular build passes none, and Settings › Add-ons doesn't appear.
pub fn run_with_addons(addons: Vec<std::sync::Arc<dyn dn_plugin_api::Plugin>>) {
    if let Err(e) = check_data_dir_variable() {
        eprintln!("{e}");
        std::process::exit(1);
    }
    init_tracing();
    let builder = tauri::Builder::default()
        // First: a second launch (e.g. from an almend:// link) hands over to this one. With
        // the `deep-link` feature the link is forwarded to the deep-link plugin below; the
        // second launch's command line is otherwise ignored.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            use tauri::Manager;
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        // almend://models/add links, from Rust only (no JS commands granted).
        .plugin(tauri_plugin_deep_link::init())
        .plugin(navigation_guard())
        // The artifact frame origin (T-ART-06): serves only the sandbox frame shell.
        // On Windows also the artifact webview's host page (artifact_child.rs, ADR-0012).
        .register_asynchronous_uri_scheme_protocol(artifacts::SCHEME, |ctx, request, responder| {
            let label = ctx.webview_label();
            // `model.complete` from the artifact webview waits for the model, so it is answered
            // later, off this thread (#863).
            if let Some(r) = artifact_child::model_request(ctx.app_handle(), label, &request) {
                let app = ctx.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    responder.respond(no_microphone(
                        artifact_child::answered(artifact_child::model_reply(app, r)).await,
                    ));
                });
                return;
            }
            // Google's Search Suggestions (#707): main window only; never in the artifact
            // webview.
            if label != artifact_child::LABEL
                && artifacts::is_frame_origin(request.uri())
                && search_suggestions::is_path(request.uri().path())
            {
                use tauri::Manager;
                let state = ctx.app_handle().state::<state::AppState>();
                responder.respond(no_microphone(search_suggestions::response(
                    &state, &request,
                )));
                return;
            }
            responder.respond(no_microphone(
                artifact_child::host_response(ctx.app_handle(), label, &request).unwrap_or_else(
                    || artifacts::frame_response(&request, label == artifact_child::LABEL),
                ),
            ));
        })
        // Used from Rust only (`commands::report_problem`): no link-click handler is injected
        // into the webview, and none of its JS commands are granted (see capabilities).
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        // Native "start this program?" confirm for local MCP servers, shown from Rust only;
        // none of the dialog plugin's JS commands are granted (see capabilities).
        .plugin(tauri_plugin_dialog::init());
    // Signed self-update, direct-download builds only (T-STORE-08). Used from Rust only
    // (`updates::check_for_update` / `install_update`); none of its JS commands are granted.
    #[cfg(feature = "updater")]
    let builder = builder.plugin(updates::plugin());
    builder
        .manage(updates::Updates::default())
        .manage(std::sync::Arc::new(artifact_bridge::Renders::default()))
        .manage(window_state::Tracker::default())
        .manage(menu::StopRequests::default())
        .manage(menu::CloseRequests::default())
        .manage(file_drop::FileDrops::default())
        .on_window_event(|window, event| {
            window_state::on_event(window, event);
            file_drop::on_window_event(window, event);
        })
        .manage(start::Start::default())
        .setup(move |app| {
            use tauri::Manager;
            let dir = data_dir().ok_or("no home directory to keep app data in")?;
            let resources = app.path().resource_dir().ok();
            let skills = agent::skills_dir(resources.as_deref());
            // The window opens first and the database on a thread of its own, so a start
            // that takes a while can say what it is doing, and one that fails can say why.
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("start".into())
                .spawn(move || start_app(handle, dir, skills, addons))?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            addons::commands::addons_list,
            addons::commands::addons_watch,
            artifact_bridge::commands::artifact_render_open,
            artifact_bridge::commands::artifact_blocked_sites,
            artifact_bridge::commands::artifact_render_close,
            artifact_bridge::commands::artifact_bridge_call,
            addons::commands::addon_views,
            addons::commands::addon_view_render,
            addons::commands::addon_view_press,
            addons::commands::addon_views_watch,
            addons::commands::addon_detail,
            addons::commands::addons_pending_consent,
            addons::commands::addon_consent,
            addons::commands::addon_set_permission,
            addons::commands::addon_set_tool_always_ask,
            addons::commands::addon_set_origin_grant,
            addons::commands::addon_set_enabled,
            addons::commands::addon_set_models_local_only,
            addons::commands::addon_cloud_consent_begin,
            addons::commands::addons_start_jobs,
            addons::commands::addons_paused,
            addons::commands::addons_set_paused,
            addons::commands::addon_set_job_enabled,
            node_commands::node_addons,
            node_commands::node_addon_consent,
            node_commands::node_connect_servers,
            node_commands::node_connect_add,
            node_commands::node_connect_remove,
            node_commands::node_connect_signin,
            node_commands::node_connect_cancel_signin,
            node_commands::node_addons_set_paused,
            addons::commands::addons_budget,
            addons::commands::addons_set_budget,
            addons::commands::addon_set_missed_rule,
            addons::commands::addon_answer_question,
            addons::commands::addon_answer_held,
            commands::app_info,
            disk_encryption::disk_encryption,
            commands::delete_all_local_data,
            commands::local_data_summary,
            commands::performance_machine,
            commands::performance_sample,
            commands::performance_disk,
            commands::performance_stop,
            commands::performance_loaded_models,
            commands::performance_gpus,
            commands::performance_unload,
            commands::report_problem,
            commands::open_link,
            commands::open_trusted_link,
            commands::list_mcp_servers,
            sandbox_permission::commands::sandbox_permission_status,
            sandbox_permission::commands::sandbox_permission_allow,
            sandbox_permission::commands::sandbox_permission_remove,
            sandbox_permission::commands::sandbox_permission_cancel,
            commands::mcp_sandbox_activity,
            commands::pick_mcp_folder,
            commands::save_mcp_server,
            commands::remove_mcp_server,
            commands::connect_catalogue,
            commands::connect_service,
            commands::connect_own_app,
            commands::restore_mcp_server,
            commands::reconnect_mcp_server,
            commands::sign_in_mcp_server,
            commands::list_mcp_tools,
            commands::set_mcp_tool_choice,
            commands::set_cloud_consent,
            commands::set_mcp_tool_always_ask,
            commands::mark_mcp_tools_reviewed,
            commands::sign_out_mcp_server,
            commands::hub_search,
            commands::hub_repo,
            commands::hub_pull,
            commands::hub_cancel,
            commands::hub_pull_status,
            commands::watch_add_links,
            start::watch_start,
            start::restart_app,
            start::data_protection,
            start::recover_with_key,
            start::start_empty,
            recovery_key::recovery_key_status,
            recovery_key::recovery_key_make,
            recovery_key::recovery_key_confirm,
            recovery_key::recovery_key_discard,
            recovery_key::recovery_key_save,
            recovery_key::recovery_key_print,
            commands::add_link_done,
            commands::hub_resolve_link,
            commands::hf_token_status,
            commands::set_hf_token,
            commands::delete_hf_token,
            commands::list_conversations,
            commands::create_conversation,
            commands::rename_conversation,
            commands::delete_conversation,
            commands::list_skills,
            commands::list_answer_skills,
            commands::skills_overview,
            commands::reload_skills,
            commands::open_skills_folder,
            commands::open_log_folder,
            commands::pick_skill_folder,
            commands::pick_skill_zip,
            commands::import_picked_skill,
            commands::cancel_skill_import,
            commands::get_chat_skill,
            commands::get_chat_thinking,
            commands::set_chat_thinking,
            commands::set_chat_skill,
            commands::set_chat_model,
            commands::restore_conversation,
            commands::discard_incognito_chat,
            projects::list_projects,
            projects::create_project,
            projects::update_project,
            projects::delete_project,
            projects::restore_project,
            projects::move_conversation,
            projects::list_project_files,
            projects::list_pins,
            projects::set_pinned,
            definitions::list_definitions,
            definitions::save_definition,
            definitions::set_definition_status,
            definitions::delete_definition,
            definitions::restore_definition,
            memory::get_memory,
            memory::set_memory_settings,
            memory::list_memories,
            memory::list_pending_memories,
            memory::memory_why,
            memory::add_memory,
            memory::edit_memory,
            memory::keep_memory,
            memory::keep_memory_source,
            memory::dismiss_memory,
            memory::dismiss_all_memories,
            memory::undo_dismiss_memories,
            memory::delete_memory,
            memory::restore_memory,
            memory::delete_all_memories,
            memory::restore_all_memories,
            memory::export_memories,
            memory_map::list_memory_entities,
            memory_map::memory_entity,
            memory_map::list_waiting_map,
            memory_map::add_memory_entity,
            memory_map::add_memory_alias,
            memory_map::remove_memory_alias,
            memory_map::remove_memory_link,
            memory_map::keep_memory_link,
            memory_map::dismiss_memory_link,
            memory_map::keep_entities_separate,
            memory_map::dismiss_memory_merge,
            memory_map::merge_memory_entities,
            memory_map::undo_memory_merge,
            memory_map::delete_memory_entity,
            memory_map::restore_memory_entity,
            projects::add_project_files,
            projects::remove_project_file,
            projects::restore_project_file,
            commands::list_block_sends,
            commands::list_messages,
            commands::get_chat_summary,
            commands::send_message,
            commands::send_repair_message,
            commands::block_check,
            commands::send_block_action,
            commands::regenerate,
            commands::edit_message,
            commands::choose_version,
            commands::chat_versions,
            commands::stop_generation,
            commands::stop_everything,
            commands::stop_everything_running,
            commands::stop_everything_watch,
            commands::close_window_watch,
            commands::close_window,
            commands::get_settings,
            commands::update_settings,
            commands::model_context,
            commands::set_model_context_size,
            commands::set_native_web_search,
            commands::set_models_on,
            commands::model_uses,
            commands::search_removed,
            commands::search_removed_in,
            commands::put_back_removed,
            commands::list_models,
            commands::check_keys,
            node_commands::node_overview,
            node_commands::node_join_begin,
            node_commands::node_join_wait,
            node_commands::node_join_cancel,
            node_commands::node_remove_device,
            node_commands::node_unpair,
            node_commands::node_forget,
            node_commands::node_sync_now,
            node_commands::node_pair_start,
            node_commands::node_pair_progress,
            node_commands::node_pair_answer,
            node_commands::node_pair_cancel,
            commands::build_features,
            commands::get_tour,
            commands::set_tour,
            node_commands::node_role,
            node_commands::node_role_activate,
            node_commands::node_role_retry,
            node_commands::node_role_discard,
            node_commands::plan_view,
            node_commands::plan_send_code,
            node_commands::plan_start_trial,
            node_commands::plan_buy,
            node_commands::plan_check_payment,
            node_commands::plan_cancel_payment,
            node_commands::plan_enter_licence,
            node_commands::plan_restore,
            node_commands::plan_refresh,
            node_commands::plan_open_subscription_page,
            node_commands::plan_reminder_shown,
            commands::set_provider_key,
            remote::add_remote_server,
            remote::add_free_plan_server,
            commands::free_plan_presets,
            commands::set_gemini_region,
            commands::check_provider_key,
            commands::refresh_provider_models,
            remote::refresh_remote_server,
            remote::remove_remote_server,
            remote::restore_remote_server,
            remote::check_remote_server,
            remote::set_remote_model_tools,
            remote::server_address,
            remote::set_remote_server_forwards,
            remote::update_remote_server,
            commands::delete_provider_key,
            commands::restore_provider_key,
            commands::watch_tools,
            commands::respond_approval,
            commands::list_unknown_outcomes,
            commands::list_activity,
            commands::export_activity,
            commands::delete_activity,
            node_commands::node_activity_status,
            node_commands::retry_node_activity,
            commands::set_activity_full_text,
            commands::resolve_unknown_outcome,
            commands::reopen_unknown_outcome,
            commands::list_artifacts,
            commands::get_artifact,
            commands::rollback_artifact,
            commands::save_artifact_repair,
            commands::list_all_artifacts,
            commands::rename_artifact,
            commands::delete_artifact,
            commands::restore_artifact,
            artifact_export::export_artifact,
            file_out::download_file,
            chat_export::export_chat,
            commands::artifact_permissions,
            commands::artifact_set_grant,
            commands::artifact_resolve_paused,
            commands::artifact_sites,
            commands::artifact_add_site,
            commands::artifact_remove_site,
            commands::artifact_clear_storage,
            commands::watch_local_models,
            commands::denylist_status,
            commands::model_check_result,
            commands::model_check_start,
            commands::model_check_stop,
            commands::model_check_delete,
            commands::download_model,
            knowledge::message_sources,
            chat_files::list_chat_files,
            chat_files::add_chat_files,
            chat_files::remove_chat_file,
            chat_files::restore_chat_file,
            chat_files::watch_file_drags,
            chat_files::add_dropped_files,
            chat_files::add_pasted_files,
            chat_files::chat_picture,
            chat_files::release_dropped_files,
            voice::voice_status,
            voice::voice_set_settings,
            voice::voice_download,
            voice::voice_cancel,
            voice::voice_transcribe,
            knowledge::knowledge_status,
            knowledge::list_unsearchable_files,
            knowledge::knowledge_download,
            knowledge::knowledge_skip_setup,
            message_search::search_messages,
            artifact_child::artifact_child_open,
            artifact_child::artifact_child_render,
            artifact_child::artifact_child_bounds,
            artifact_child::artifact_child_focus,
            artifact_child::artifact_child_close,
            artifact_child::artifact_child_probe,
            artifact_child::artifact_child_probe_report,
            artifact_child::artifact_child_state,
            titlebar::titlebar_double_click,
            commands::pause_download,
            commands::remove_local_model,
            commands::undo_remove_local_model,
            commands::local_model_use,
            commands::stop_using_local_model,
            commands::list_hidden_local_models,
            commands::use_local_model_again,
            commands::preview_cache_removal,
            commands::delete_cache_local_model,
            commands::cancel_download,
            commands::check_model_tools,
            updates::check_for_update,
            updates::install_update,
            updates::launch_update_check,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Almend Desktop")
        .run(|app, event| {
            // Tauri exits without dropping managed state: stop MCP servers (and their
            // process trees) explicitly, with a bound so a stuck server can't hang quit.
            // Save the window while it still exists (⌘Q on macOS closes it before Exit).
            if let tauri::RunEvent::ExitRequested { .. } = event {
                window_state::persist(app);
            }
            if let tauri::RunEvent::Exit = event {
                use tauri::Manager;
                window_state::persist_at_exit(app);
                // An incognito chat is deleted when Almend closes (a crash is caught at the
                // next start).
                if let Some(state) = app.try_state::<std::sync::Arc<state::AppState>>() {
                    state.discard_incognito_at_exit();
                }
                // This computer's own Node (if one runs) stops with the app.
                if let Some(state) = app.try_state::<std::sync::Arc<state::AppState>>() {
                    node_host::stop_at_exit(&state);
                }
                // Downloads stop; their partial files resume next time.
                if let Some(local) = app
                    .try_state::<std::sync::Arc<state::AppState>>()
                    .and_then(|s| s.models.local.clone())
                {
                    local.pause_all();
                }
                free_models_at_exit(app);
                let executor = app
                    .try_state::<std::sync::Arc<state::AppState>>()
                    .and_then(|s| s.executor.clone());
                if let Some(executor) = executor {
                    // Activity rows still being written get one retry budget, then quit goes on.
                    if !executor.flush_activity_on_quit() {
                        tracing::warn!("some activity rows were still being written at quit");
                    }
                    // Concurrent, each server bounded on its own (one stuck server can't
                    // keep the others alive or hang quit).
                    let stuck = tauri::async_runtime::block_on(
                        executor.shutdown_all(std::time::Duration::from_millis(1500)),
                    );
                    if stuck > 0 {
                        tracing::warn!("{stuck} MCP server(s) did not stop in time");
                    }
                }
            }
        });
}

/// Frees every loaded local model before the process exits (#1082): llama.cpp's Metal teardown
/// runs from C++ static destructors inside `exit`, and aborts if a model or context is still
/// alive then, which macOS reports as "quit unexpectedly". Replies still running are cancelled
/// first. Bounded, so a model that won't let go can't hang quit: it is logged and quit goes on.
fn free_models_at_exit<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    use tauri::Manager;
    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    let Some(state) = app.try_state::<std::sync::Arc<state::AppState>>() else {
        return;
    };
    let Some(local) = state.models.local.clone() else {
        return;
    };
    let freed = tauri::async_runtime::block_on(async {
        tokio::time::timeout(WAIT, async {
            state
                .stop_all_and_wait(std::time::Duration::from_secs(2))
                .await;
            local.close().await;
            // A model a reply held unloads on its own thread once the reply lets go.
            while dn_inference::llamacpp::live_workers() > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
    });
    if freed.is_err() {
        tracing::warn!("a local model was still loaded at quit");
    }
}

/// Every page on the artifact scheme (artifact frames, the Windows artifact webview's page,
/// Google's Search Suggestions) is refused the microphone explicitly (ADR-0026 §2.3). The
/// app's own pages allow it only for themselves (`Permissions-Policy` in tauri.conf.json).
/// What enforces it differs by engine. WebView2 (Windows) honours the header. WebKit (macOS,
/// Linux) ignores `Permissions-Policy`; there the protection is that artifacts and search
/// suggestions run in sandboxed iframes with an empty `allow` (`frame.ts`,
/// `SearchSuggestions.tsx`), and wry grants mic requests without checking the origin. So
/// no artifact may get a top-level webview on macOS or Linux before #827 lands.
pub const NO_MICROPHONE: &str = "microphone=()";

fn no_microphone<T>(mut r: tauri::http::Response<T>) -> tauri::http::Response<T> {
    r.headers_mut().insert(
        "Permissions-Policy",
        tauri::http::HeaderValue::from_static(NO_MICROPHONE),
    );
    r
}

#[cfg(test)]
mod microphone_tests {
    /// Dictation (ADR-0026 §2.3): the app's pages may use the microphone, artifact pages never.
    #[test]
    fn only_the_app_pages_may_use_the_microphone() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            conf["app"]["security"]["headers"]["Permissions-Policy"],
            "microphone=(self)"
        );
        let r = super::no_microphone(tauri::http::Response::new(()));
        assert_eq!(r.headers()["Permissions-Policy"], super::NO_MICROPHONE);
        assert_eq!(super::NO_MICROPHONE, "microphone=()");
    }

    #[test]
    fn the_mac_permission_text_is_the_approved_one() {
        let plist = include_str!("../Info.plist");
        assert!(plist.contains("<key>NSMicrophoneUsageDescription</key>"));
        assert!(plist.contains(
            "<string>Almend uses the microphone only when you press the mic button.</string>"
        ));
        assert!(
            include_str!("../Entitlements.plist").contains("com.apple.security.device.audio-input")
        );
        let mac: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.macos.conf.json")).unwrap();
        assert_eq!(mac["bundle"]["macOS"]["entitlements"], "Entitlements.plist");
    }
}

#[cfg(test)]
mod tests {
    use super::{allowed_navigation, refuse_old_data_dir_name};
    use std::ffi::OsString;

    #[test]
    fn the_old_data_dir_name_alone_refuses_and_says_what_to_rename() {
        let os = |s: &str| Some(OsString::from(s));
        let e = refuse_old_data_dir_name(os("/data/almend"), None).unwrap_err();
        assert_eq!(
            e,
            "DEMIOS_DATA_DIR is no longer read. Rename it to ALMEND_DATA_DIR to keep using /data/almend."
        );
        // An empty new name counts as not set.
        assert!(refuse_old_data_dir_name(os("/data/almend"), os("")).is_err());
        // Nothing to refuse: neither set, only the new one, both (the new one wins), or an empty old one.
        assert!(refuse_old_data_dir_name(None, None).is_ok());
        assert!(refuse_old_data_dir_name(None, os("/new")).is_ok());
        assert!(refuse_old_data_dir_name(os("/old"), os("/new")).is_ok());
        assert!(refuse_old_data_dir_name(os(""), None).is_ok());
    }

    #[test]
    fn the_check_is_skipped_under_test() {
        assert!(super::check_data_dir_variable().is_ok());
    }

    #[test]
    fn navigation_is_limited_to_the_app() {
        for ok in [
            "tauri://localhost/",
            "http://tauri.localhost/index.html",
            "https://tauri.localhost/",
            "artifact://localhost/frame/",
            "artifact://localhost/frame/?net=1",
            "http://artifact.localhost/frame/",
        ] {
            assert!(allowed_navigation(&ok.parse().unwrap()), "{ok}");
        }
        for bad in [
            "https://example.com/",
            "http://localhost:8080/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "tauri://evil/",
            "artifact://localhost/",
            "artifact://localhost/other",
            "artifact://evil/frame/",
            "https://artifact.localhost/frame/",
            "http://artifact.localhost/x",
        ] {
            assert!(!allowed_navigation(&bad.parse().unwrap()), "{bad}");
        }
        assert_eq!(
            allowed_navigation(&"http://localhost:1420/".parse().unwrap()),
            cfg!(debug_assertions)
        );
    }

    /// The webview gets only the app's own commands: no plugin permission at all, in
    /// particular none of the opener's (it is used from Rust only).
    #[test]
    fn capabilities_grant_no_plugin_permissions() {
        let caps: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let perms = caps["permissions"].as_array().unwrap();
        assert!(!perms.is_empty());
        for p in perms {
            let id = p
                .as_str()
                .or_else(|| p["identifier"].as_str())
                .unwrap_or_default();
            assert!(
                !id.starts_with("opener:"),
                "opener permission granted: {id}"
            );
            assert!(
                id.starts_with("allow-") || id.starts_with("core:window:allow-start-dragging"),
                "unexpected permission: {id}"
            );
        }
    }

    #[test]
    fn only_dev_builds_and_appimages_register_the_scheme_themselves() {
        assert!(super::register_scheme_at_runtime(true, false));
        assert!(
            !super::register_scheme_at_runtime(false, false),
            "installed releases don't"
        );
        assert_eq!(
            super::register_scheme_at_runtime(false, true),
            cfg!(target_os = "linux"),
            "an AppImage on Linux does"
        );
    }
}

#[cfg(test)]
mod capability_tests {
    /// Tauri's own `freezePrototype` is off in every config (it reached Windows artifact
    /// frames too), and every webview that any capability names gets the app's copy of the
    /// script instead (`window_state::FROZEN_WEBVIEWS`). A future webview with a capability
    /// (an installed app's window, say) fails here until it gets the freeze too.
    #[test]
    fn every_webview_with_a_capability_has_its_prototype_frozen() {
        for (name, text) in [
            ("tauri.conf.json", include_str!("../tauri.conf.json")),
            (
                "tauri.macos.conf.json",
                include_str!("../tauri.macos.conf.json"),
            ),
            (
                "tauri.windows.conf.json",
                include_str!("../tauri.windows.conf.json"),
            ),
            (
                "tauri.sandbox.conf.json",
                include_str!("../tauri.sandbox.conf.json"),
            ),
            (
                "tauri.updater.conf.json",
                include_str!("../tauri.updater.conf.json"),
            ),
            (
                "tauri.vulkan-linux.conf.json",
                include_str!("../tauri.vulkan-linux.conf.json"),
            ),
            (
                "tauri.vulkan-windows.conf.json",
                include_str!("../tauri.vulkan-windows.conf.json"),
            ),
        ] {
            let conf: serde_json::Value = serde_json::from_str(text).unwrap();
            let freeze = &conf["app"]["security"]["freezePrototype"];
            if name == "tauri.conf.json" {
                assert_eq!(freeze, false, "{name}");
            } else {
                assert!(
                    freeze.is_null() || freeze == false,
                    "{name} turns Tauri's freeze back on"
                );
            }
        }
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/capabilities");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let cap: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let webviews = cap["webviews"].as_array();
            assert!(
                webviews.is_some(),
                "{}: a capability names its webviews",
                path.display()
            );
            for w in webviews.unwrap() {
                let w = w.as_str().unwrap();
                assert!(
                    crate::window_state::FROZEN_WEBVIEWS.contains(&w),
                    "{}: webview {w:?} has a capability but no frozen prototype",
                    path.display()
                );
            }
        }
        assert!(
            crate::window_state::FREEZE_PROTOTYPE_SCRIPT
                .contains("Object.freeze(Object.prototype)")
        );
    }

    #[test]
    fn capability_is_scoped_to_the_main_webview_only() {
        let cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        assert_eq!(cap["webviews"], serde_json::json!(["main"]));
        assert!(
            cap.get("windows").is_none(),
            "a `windows` entry would grant every webview in that window"
        );
        assert!(
            cap.get("remote").is_none(),
            "no remote origin may call app commands"
        );
        assert!(cap.get("local").is_none_or(|l| l == true));
    }

    /// Tauri's capability patterns: `*` matches any run of characters, `?` one character.
    fn glob_matches(pattern: &str, name: &str) -> bool {
        fn go(p: &[u8], n: &[u8]) -> bool {
            match (p.first(), n.first()) {
                (None, None) => true,
                (Some(b'*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
                (Some(b'?'), Some(_)) => go(&p[1..], &n[1..]),
                (Some(a), Some(b)) if a == b => go(&p[1..], &n[1..]),
                _ => false,
            }
        }
        go(pattern.as_bytes(), name.as_bytes())
    }

    #[test]
    fn glob_matching_follows_tauri() {
        assert!(glob_matches("*", "artifact"));
        assert!(glob_matches("art*", "artifact"));
        assert!(glob_matches("m?in", "main"));
        assert!(glob_matches("*a*", "main"));
        assert!(!glob_matches("main", "artifact"));
        assert!(!glob_matches("ma", "main"));
    }

    /// The Windows artifact webview's isolation is that no capability can reach it (ADR-0012):
    /// in **every** capability file, no `webviews` entry may match `artifact` (by name or
    /// pattern), and no `windows` entry may match the `main` window, which holds both webviews.
    #[test]
    fn no_capability_reaches_the_artifact_webview() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/capabilities");
        let mut files = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            files += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            let cap: serde_json::Value = serde_json::from_str(&text).unwrap();
            let names = |key: &str| -> Vec<String> {
                cap[key]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|v| v.as_str().expect("capability names are strings").to_owned())
                            .collect()
                    })
                    .unwrap_or_default()
            };
            for w in names("webviews") {
                assert!(
                    !glob_matches(&w, crate::artifact_child::LABEL),
                    "{}: webviews entry {w:?} matches the artifact webview",
                    path.display()
                );
            }
            for w in names("windows") {
                assert!(
                    !glob_matches(&w, "main") && !glob_matches(&w, crate::artifact_child::LABEL),
                    "{}: windows entry {w:?} matches the main window, which holds the artifact webview",
                    path.display()
                );
            }
        }
        assert!(files > 0, "no capability files found in {dir}");
    }

    /// The main window is created by `window_state::open`, after setup, hidden until it is
    /// placed (#195). If Tauri built it from the config, the page would load before it is
    /// placed and the placement would undo a resize made meanwhile. The platform files
    /// replace the whole `windows` list, so each one has to say it.
    #[test]
    fn main_window_is_created_hidden_by_setup() {
        let files = [
            ("tauri.conf.json", include_str!("../tauri.conf.json")),
            (
                "tauri.windows.conf.json",
                include_str!("../tauri.windows.conf.json"),
            ),
            (
                "tauri.macos.conf.json",
                include_str!("../tauri.macos.conf.json"),
            ),
        ];
        for (name, text) in files {
            let conf: serde_json::Value = serde_json::from_str(text).unwrap();
            let windows = conf["app"]["windows"].as_array();
            let Some(windows) = windows else {
                continue;
            };
            let main = windows
                .iter()
                .find(|w| w["label"] == crate::window_state::MAIN)
                .unwrap_or_else(|| panic!("{name}: no main window"));
            assert_eq!(
                main["create"], false,
                "{name}: Tauri would create the window before setup"
            );
            assert_eq!(
                main["visible"], false,
                "{name}: the window would show before it is placed"
            );
        }
        // No other config file replaces the windows list unseen.
        for e in std::fs::read_dir(env!("CARGO_MANIFEST_DIR")).unwrap() {
            let name = e.unwrap().file_name().into_string().unwrap();
            if name.starts_with("tauri.")
                && name.ends_with(".json")
                && !files.iter().any(|f| f.0 == name)
            {
                let text = std::fs::read_to_string(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(&name),
                )
                .unwrap();
                let conf: serde_json::Value = serde_json::from_str(&text).unwrap();
                assert!(
                    conf["app"]["windows"].is_null(),
                    "{name} sets windows: add it to this test"
                );
            }
        }
    }
}
