//! Typed IPC commands. Each one is listed in `build.rs` and granted explicitly in
//! `capabilities/default.json`; nothing else is callable from the webview.
//! The TypeScript side mirrors these signatures in `ui/src/ipc/commands.ts`.
//!
//! SQLite and the key store are blocking, so every command that touches them runs on a
//! blocking thread ([`blocking`]) instead of a tokio worker.

use crate::chat::{self, ChatEvent, TurnStarted};
use crate::error::{IpcError, IpcResult};
use crate::models::{self, ModelCatalog};
use crate::secrets::{KeyCheck, Secret};
use crate::settings::Settings;
use crate::state::{AppState, ToolEvent, ToolSnapshot};
use dn_core::Id;
use dn_store::chat::{self as store, Conversation, StoredMessage};
use dn_tools::ApprovalDecision;
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;
use tauri::State;
use tauri::ipc::Channel;

pub(crate) type AppStateRef<'a> = State<'a, Arc<AppState>>;

pub(crate) async fn blocking<T: Send + 'static>(
    state: &AppStateRef<'_>,
    f: impl FnOnce(&Arc<AppState>) -> IpcResult<T> + Send + 'static,
) -> IpcResult<T> {
    blocking_on(state.inner(), f).await
}

/// [`blocking`] for work that holds the state itself (a task that outlives the command).
pub(crate) async fn blocking_on<T: Send + 'static>(
    st: &Arc<AppState>,
    f: impl FnOnce(&Arc<AppState>) -> IpcResult<T> + Send + 'static,
) -> IpcResult<T> {
    let st = Arc::clone(st);
    tauri::async_runtime::spawn_blocking(move || f(&st))
        .await
        .map_err(|e| {
            tracing::warn!("blocking task failed: {e}");
            IpcError::new("internal", "Something went wrong. Try again.")
        })?
}

/// What the chat learns about an inline block (ADR-0034): the one component that passed, or
/// why it did not. The UI draws only a component that came back here.
#[derive(Debug, Serialize)]
pub struct BlockCheck {
    pub component: Option<serde_json::Value>,
    pub problems: Vec<String>,
}

/// Checks the argument of one `show_block` call against the catalog. The same check ran when
/// the model made the call; it runs again so the window never trusts what it was handed.
#[tauri::command]
pub fn block_check(arguments: serde_json::Value) -> BlockCheck {
    match dn_blocks::check_value(&arguments) {
        Ok(b) => BlockCheck {
            component: Some(b.component),
            problems: vec![],
        },
        Err(problems) => BlockCheck {
            component: None,
            problems,
        },
    }
}

#[derive(Debug, Serialize)]
pub struct AppInfo {
    pub version: &'static str,
    pub dev_fake_model: bool,
    pub data_dir: Option<String>,
    /// Where downloaded models live (shared with the `dn` CLI).
    pub models_dir: Option<String>,
    /// How this build gets updates (T-STORE-08).
    pub updates: crate::updates::UpdateMode,
    /// Commit the build was made from, set by CI (`ALMEND_BUILD_COMMIT`); `None` for local builds.
    pub commit: Option<&'static str>,
    /// Build channel set by CI (`ALMEND_BUILD_CHANNEL`, e.g. `preview`); `None` for local builds.
    pub channel: Option<&'static str>,
    /// Why the assistant's instructions (`skills/`) didn't load, if they didn't; chats
    /// can't start until this is fixed (#141).
    pub agent_error: Option<String>,
}

#[tauri::command]
pub async fn app_info(app: tauri::AppHandle, state: AppStateRef<'_>) -> IpcResult<AppInfo> {
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        dev_fake_model: cfg!(fake_model),
        data_dir: crate::data_dir().map(|p| p.display().to_string()),
        models_dir: state
            .models
            .local
            .as_ref()
            .map(|l| l.dir().display().to_string()),
        updates: crate::updates::current_mode(app.config()),
        commit: option_env!("ALMEND_BUILD_COMMIT").filter(|c| !c.is_empty()),
        channel: option_env!("ALMEND_BUILD_CHANNEL").filter(|c| !c.is_empty()),
        agent_error: state.agent.load_error().map(str::to_owned),
    })
}

/// Opens the "Report a problem" / "Report this answer" form in the system browser
/// (T-STORE-14). The URL is fixed in [`crate::support`]. For an answer the webview passes the
/// message id and the model ref is read from the database, so the webview can't choose what
/// goes into the URL.
#[tauri::command]
pub async fn report_problem(
    app: tauri::AppHandle,
    state: AppStateRef<'_>,
    kind: crate::support::ReportKind,
    message_id: Option<Id>,
) -> IpcResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let model = match (kind, message_id) {
        (crate::support::ReportKind::Answer, Some(id)) => {
            blocking(&state, move |s| {
                let m = store::get_message(&*s.db()?, id)?;
                Ok(crate::support::answer_model(&m))
            })
            .await?
        }
        _ => None,
    };
    let url = crate::support::report_url(
        kind,
        env!("CARGO_PKG_VERSION"),
        &crate::support::os_label(),
        model.as_ref(),
    );
    app.opener().open_url(url, None::<&str>).map_err(|e| {
        tracing::warn!("could not open the browser: {e}");
        IpcError::new(
            "unavailable",
            "Couldn't open your browser. Report at github.com/mimshavandi/almend-desktop/issues.",
        )
    })
}

/// What "Delete all local data" removes, for the confirm dialog.
#[derive(Debug, Serialize)]
pub struct LocalDataSummary {
    pub conversations: usize,
    pub projects: usize,
    /// Artifacts in the database (all versions go with them).
    pub artifacts: u64,
    pub data_dir: Option<String>,
    pub models_dir: Option<String>,
    pub models_bytes: u64,
    /// Keychain entries in the user's words ("OpenAI key", "Hugging Face token", …), and
    /// why the list may be incomplete when the keychain failed.
    pub keychain: crate::state::KeychainEntries,
    /// The database is encrypted: deleting ends with a restart, and the key goes too.
    pub encrypted: bool,
}

#[tauri::command]
pub async fn local_data_summary(state: AppStateRef<'_>) -> IpcResult<LocalDataSummary> {
    blocking(&state, |s| {
        let (conversations, projects, artifacts) = {
            let db = s.db()?;
            let n = store::list_conversations(&db)?.len();
            let p = dn_store::project::list_projects(&db)?.len();
            let a = dn_artifacts::ArtifactStore::new(&db)
                .counts()
                .map(|(a, _)| a)
                .map_err(|e| {
                    tracing::warn!("could not count artifacts: {e}");
                    IpcError::new("storage", "Could not read local data.")
                })?;
            (n, p, a)
        };
        let local = s.models.local.as_ref();
        Ok(LocalDataSummary {
            conversations,
            projects,
            artifacts,
            data_dir: crate::data_dir().map(|p| p.display().to_string()),
            models_dir: local.map(|l| l.dir().display().to_string()),
            models_bytes: local.map(|l| l.disk_usage()).unwrap_or(0),
            keychain: s.keychain_entries(),
            encrypted: s.encrypted_db_path().is_some(),
        })
    })
    .await
}

/// Settings › Performance: what this computer is (asked once when the tab opens).
#[tauri::command]
pub async fn performance_machine(state: AppStateRef<'_>) -> IpcResult<crate::performance::Machine> {
    blocking(&state, |_| {
        Ok(crate::performance::machine(crate::data_dir().as_deref()))
    })
    .await
}

/// One reading of Almend's use of the computer (the tab asks every two seconds while open).
#[tauri::command]
pub async fn performance_sample(state: AppStateRef<'_>) -> IpcResult<crate::performance::Sample> {
    blocking(&state, |_| {
        crate::performance::sample()
            .ok_or_else(|| IpcError::new("internal", "Almend's own use couldn't be read."))
    })
    .await
}

/// Where Almend's disk use goes. Reused for a minute; closing the tab stops it.
#[tauri::command]
pub async fn performance_disk(state: AppStateRef<'_>) -> IpcResult<crate::performance::DiskUse> {
    blocking(&state, |s| {
        let dir = crate::data_dir()
            .ok_or_else(|| IpcError::new("storage", "Almend's folder couldn't be found."))?;
        let local = s.models.local.as_ref();
        crate::performance::disk_use(&dir, local.map(|l| l.dir()))
            .map_err(|_| IpcError::new("cancelled", "Stopped: the tab was closed."))
    })
    .await
}

/// The chat models held in memory now (an estimate of what each takes; see `LoadedChatModel`).
#[tauri::command]
pub async fn performance_loaded_models(
    state: AppStateRef<'_>,
) -> IpcResult<Vec<crate::local::LoadedChatModel>> {
    Ok(match state.models.local.as_ref() {
        Some(local) => local.loaded_chat_models().await,
        None => vec![],
    })
}

/// The computer's graphics devices with their total and free memory.
#[tauri::command]
pub async fn performance_gpus(
    state: AppStateRef<'_>,
) -> IpcResult<Vec<dn_inference::llamacpp::DeviceInfo>> {
    blocking(&state, |_| {
        crate::local::gpu_devices().map_err(|e| match e {
            dn_core::CoreError::ModelUnavailable { user_message, .. } => {
                IpcError::new("gpus_unavailable", user_message)
            }
            _ => IpcError::new(
                "gpus_unavailable",
                "The computer's graphics devices couldn't be listed.",
            ),
        })
    })
    .await
}

/// Takes a chat model out of memory. It is loaded again by the next message to it.
#[tauri::command]
pub async fn performance_unload(state: AppStateRef<'_>, id: String) -> IpcResult<()> {
    use crate::local::UnloadError;
    let Some(local) = state.models.local.as_ref() else {
        return Err(IpcError::new(
            "not_loaded",
            UnloadError::NotLoaded.to_string(),
        ));
    };
    local.unload_chat(&id).await.map_err(unload_error)
}

/// What the window is told when a model can't be unloaded: a code to act on and the message
/// as plain text.
fn unload_error(e: crate::local::UnloadError) -> IpcError {
    use crate::local::UnloadError;
    let code = match e {
        UnloadError::NotLoaded => "not_loaded",
        UnloadError::Busy { .. } => "busy",
        UnloadError::Loading => "loading",
    };
    IpcError::new(code, e.to_string())
}

/// The Performance tab closed: stop measuring the disk.
#[tauri::command]
pub fn performance_stop() {
    crate::performance::stop();
}

/// "Delete all local data" (T-STORE-11): stops replies and downloads, then deletes chats,
/// settings, tool history, downloaded models, keychain entries and webview storage. It
/// keeps going after a failure and reports what could not be deleted. The UI reloads after.
#[tauri::command]
pub async fn delete_all_local_data(
    app: tauri::AppHandle,
    state: AppStateRef<'_>,
    webview: tauri::Webview,
) -> IpcResult<()> {
    let mut failed = state.delete_all_local_data().await;
    if let Err(e) = webview.clear_all_browsing_data() {
        tracing::warn!("could not clear webview storage: {e}");
        failed.push("window storage");
    }
    if failed.is_empty() {
        // The encrypted database and its keys file are open here: with the key removed,
        // they are deleted by the next start, which is a new install. Only when nothing
        // else failed: otherwise the person tries again and the app goes on as it is.
        if let Some(db) = state.encrypted_db_path() {
            let st = Arc::clone(state.inner());
            let more = tauri::async_runtime::spawn_blocking(move || {
                crate::data_key::delete_live(&db, st.keys.store.as_ref())
            })
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("delete task failed: {e}");
                vec!["your data file and its key file"]
            });
            if more.contains(&crate::data_key::DELETE_PENDING) {
                return Err(IpcError::new(
                    "partial",
                    "Almend couldn't undo the deletion it started. Close Almend now; the next time it opens, it finishes deleting your data.",
                ));
            }
            if !more.is_empty() {
                return Err(IpcError::new(
                    "partial",
                    format!(
                        "Some data could not be deleted: {}. Try again.",
                        more.join(", ")
                    ),
                ));
            }
            // It has no result to check: the app exits at once, and if the runtime can't be
            // asked to, Tauri restarts the process itself. The page stays on its busy dialog
            // until then (the summary's `encrypted`), so nothing is written meanwhile.
            app.request_restart();
        }
        Ok(())
    } else {
        Err(IpcError::new(
            "partial",
            format!(
                "Some data could not be deleted: {}. Try again.",
                failed.join(", ")
            ),
        ))
    }
}

#[tauri::command]
pub async fn list_conversations(state: AppStateRef<'_>) -> IpcResult<Vec<Conversation>> {
    after_first_scan(&state).await;
    blocking(&state, |s| {
        // A chat kept under an id that has changed is on its current id before it is listed (#1664).
        follow_renamed_models(s, s.settings()?)?;
        Ok(store::list_conversations(&*s.db()?)?)
    })
    .await
}

/// How long the lists wait for the scan for found files that starts with the app (see
/// [`follow_renamed_models`]); a scan that is slower is picked up by the next listing.
const SCAN_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

async fn after_first_scan(s: &AppState) {
    if let Some(local) = &s.models.local {
        local.first_scan(SCAN_WAIT).await;
    }
}

#[tauri::command]
pub async fn create_conversation(
    state: AppStateRef<'_>,
    project_id: Option<Id>,
    incognito: Option<bool>,
    model: Option<String>,
) -> IpcResult<Conversation> {
    let incognito = incognito.unwrap_or(false);
    blocking(&state, move |s| {
        crate::chat::create_chat(s, project_id, incognito, model.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn rename_conversation(
    state: AppStateRef<'_>,
    conversation_id: Id,
    title: String,
) -> IpcResult<()> {
    let title = title.trim().to_string();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(IpcError::invalid("Title must be 1–200 characters."));
    }
    blocking(&state, move |s| {
        store::rename_conversation(&*s.db()?, conversation_id, &title)?;
        crate::knowledge::chat_changed(conversation_id);
        Ok(())
    })
    .await
}

/// The chat skills in the library (T-SKL-01), for the composer's picker.
#[tauri::command]
pub async fn list_skills(state: AppStateRef<'_>) -> IpcResult<Vec<crate::skills::SkillInfo>> {
    Ok(state.skills.list())
}

/// Settings › Skills: every skill, the user's files that didn't load and why, and the
/// user's skills folder.
#[tauri::command]
pub async fn skills_overview(state: AppStateRef<'_>) -> IpcResult<crate::skills::SkillsOverview> {
    Ok(state.skills.overview())
}

/// Reads the skills folders again. Chats keep their choice; one whose skill is gone uses
/// none until the user picks another.
#[tauri::command]
pub async fn reload_skills(state: AppStateRef<'_>) -> IpcResult<crate::skills::SkillsOverview> {
    let st = Arc::clone(&*state);
    tauri::async_runtime::spawn_blocking(move || {
        st.skills.reload();
        st.skills.overview()
    })
    .await
    .map_err(|_| IpcError::new("internal", "Couldn't reload the skills."))
}

/// What checking a picked skill gave: what to read, or why it can't be imported.
#[derive(serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PickOutcome {
    Review {
        review: crate::skill_import::Review,
    },
    Refused {
        refusal: crate::skill_import::Refusal,
    },
}

/// Settings › Skills › Add skill › Import: opens the folder picker and checks the pick: the review the person reads before anything is saved, or why the skill can't be imported. The
/// app keeps the chosen path; the page never sends one, so it can't make the app copy a
/// folder the person didn't choose. `None` when the picker is closed.
#[tauri::command]
pub async fn pick_skill_folder(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: AppStateRef<'_>,
) -> IpcResult<Option<PickOutcome>> {
    use tauri_plugin_dialog::DialogExt;
    state.skills.set_pending_import(None);
    let user = state
        .skills
        .user_dir()
        .map(Path::to_path_buf)
        .ok_or_else(|| IpcError::new("unavailable", "There is no skills folder in this build."))?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Choose a skill folder to import")
        .set_parent(&window)
        .pick_folder(move |picked| {
            let _ = tx.send(picked);
        });
    let picked = rx.await.map_err(|_| {
        IpcError::new(
            "internal",
            "The folder picker closed unexpectedly. Try again.",
        )
    })?;
    let Some(picked) = picked else {
        state.skills.set_pending_import(None);
        return Ok(None);
    };
    let path = picked
        .into_path()
        .map_err(|_| IpcError::invalid("That isn't a folder on this computer."))?;
    let st = Arc::clone(&*state);
    let checked = tauri::async_runtime::spawn_blocking(move || {
        let root = crate::skill_import::stage_folder(&path, &user)?;
        let r = crate::skill_import::review(&root, &user, |n| st.skills.is_builtin_name(n));
        if r.is_ok() {
            st.skills.set_pending_import(Some(root));
        } else {
            crate::skill_import::discard_extracted(&root, &user);
        }
        r
    })
    .await
    .map_err(|_| IpcError::new("internal", "Couldn't check the folder."))?;
    Ok(Some(match checked {
        Ok(review) => PickOutcome::Review { review },
        Err(refusal) => PickOutcome::Refused { refusal },
    }))
}

/// Settings › Skills › Add skill › Import a .zip: the same as `pick_skill_folder` for a zip
/// file. The zip is unpacked into a hidden folder next to the skills folder, with its entries
/// checked as they are read, and the unpacked folder is what the review shows and Add skill
/// copies. The app keeps it until the person adds the skill or cancels.
#[tauri::command]
pub async fn pick_skill_zip(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: AppStateRef<'_>,
) -> IpcResult<Option<PickOutcome>> {
    use tauri_plugin_dialog::DialogExt;
    state.skills.set_pending_import(None);
    let user = state
        .skills
        .user_dir()
        .map(Path::to_path_buf)
        .ok_or_else(|| IpcError::new("unavailable", "There is no skills folder in this build."))?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Choose a skill .zip file to import")
        .add_filter("Zip file", &["zip"])
        .set_parent(&window)
        .pick_file(move |picked| {
            let _ = tx.send(picked);
        });
    let picked = rx.await.map_err(|_| {
        IpcError::new(
            "internal",
            "The file picker closed unexpectedly. Try again.",
        )
    })?;
    let Some(picked) = picked else {
        return Ok(None);
    };
    let path = picked
        .into_path()
        .map_err(|_| IpcError::invalid("That isn't a file on this computer."))?;
    let st = Arc::clone(&*state);
    let checked = tauri::async_runtime::spawn_blocking(move || {
        let root = crate::skill_import::extract_zip(&path, &user)?;
        let r = crate::skill_import::review(&root, &user, |n| st.skills.is_builtin_name(n));
        if r.is_ok() {
            st.skills.set_pending_import(Some(root));
        } else {
            crate::skill_import::discard_extracted(&root, &user);
        }
        r
    })
    .await
    .map_err(|_| IpcError::new("internal", "Couldn't check the zip."))?;
    Ok(Some(match checked {
        Ok(review) => PickOutcome::Review { review },
        Err(refusal) => PickOutcome::Refused { refusal },
    }))
}

/// The person cancelled the replace question: forget the pick.
#[tauri::command]
pub async fn cancel_skill_import(state: AppStateRef<'_>) -> IpcResult<()> {
    state.skills.set_pending_import(None);
    Ok(())
}

/// What an import gave: the skill's name and the list as it is now.
#[derive(serde::Serialize)]
pub struct ImportedSkill {
    pub name: String,
    pub overview: crate::skills::SkillsOverview,
}

/// Copies the folder the person just picked into the skills folder and reads the folders
/// again, so it loads (or is reported) exactly as a hand-placed skill is. A skill of the same
/// name is replaced only with `replace: true`, which the page sends after asking.
#[tauri::command]
pub async fn import_picked_skill(
    state: AppStateRef<'_>,
    replace: bool,
) -> IpcResult<ImportedSkill> {
    let st = Arc::clone(&*state);
    let user =
        st.skills.user_dir().map(Path::to_path_buf).ok_or_else(|| {
            IpcError::new("unavailable", "There is no skills folder in this build.")
        })?;
    let Some(src) = st.skills.take_pending_import() else {
        return Err(IpcError::invalid("Choose a skill folder first."));
    };
    tauri::async_runtime::spawn_blocking(move || {
        match crate::skill_import::import(&src, &user, replace, |p| {
            crate::skills::check_staged(&st.skills, p)
        }) {
            Ok(name) => {
                crate::skill_import::discard_extracted(&src, &user);
                st.skills.reload();
                Ok(ImportedSkill {
                    name,
                    overview: st.skills.overview(),
                })
            }
            Err(crate::skill_import::Refused::Exists(name)) => {
                // Asking again needs the pick; keep it.
                st.skills.set_pending_import(Some(src));
                Err(IpcError::new(
                    "exists",
                    format!("You already have a skill called \"{name}\"."),
                ))
            }
            Err(crate::skill_import::Refused::Blocked(m)) => {
                crate::skill_import::discard_extracted(&src, &user);
                Err(IpcError::invalid(format!(
                    "{m} Nothing in your skills folder changed."
                )))
            }
            Err(crate::skill_import::Refused::Other(m)) => {
                crate::skill_import::discard_extracted(&src, &user);
                Err(IpcError::invalid(m))
            }
        }
    })
    .await
    .map_err(|_| IpcError::new("internal", "Couldn't import the skill."))?
}

/// Opens the user's skills folder in the file manager, creating it first. The path is the
/// app's own; the webview can't pass one.
#[tauri::command]
pub async fn open_skills_folder(app: tauri::AppHandle, state: AppStateRef<'_>) -> IpcResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let dir = state
        .skills
        .user_dir()
        .map(Path::to_path_buf)
        .ok_or_else(|| IpcError::new("unavailable", "There is no skills folder in this build."))?;
    std::fs::create_dir_all(&dir).map_err(|e| {
        tracing::warn!("could not create the skills folder: {e}");
        IpcError::new("unavailable", "Couldn't create the skills folder.")
    })?;
    app.opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|e| {
            tracing::warn!("could not open the skills folder: {e}");
            IpcError::new("unavailable", "Couldn't open the skills folder.")
        })
}

/// Opens the folder with the app's log files (#2107) in the file manager. The path is the
/// app's own; the webview can't pass one.
#[tauri::command]
pub async fn open_log_folder(app: tauri::AppHandle) -> IpcResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let dir = crate::data_dir()
        .map(|d| crate::log_file::dir(&d))
        .ok_or_else(|| IpcError::new("unavailable", "There is no data folder for the log."))?;
    std::fs::create_dir_all(&dir).map_err(|e| {
        tracing::warn!("could not create the log folder: {e}");
        IpcError::new("unavailable", "Couldn't create the log folder.")
    })?;
    app.opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|e| {
            tracing::warn!("could not open the log folder: {e}");
            IpcError::new("unavailable", "Couldn't open the log folder.")
        })
}

/// The answers of a chat that were written with a skill, with the skill's label then.
#[tauri::command]
pub async fn list_answer_skills(
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<Vec<crate::skills::AnswerSkill>> {
    blocking(&state, move |s| {
        Ok(crate::skills::answer_skills(&*s.db()?, conversation_id)?)
    })
    .await
}

/// The skill a chat uses, or `null`. A saved skill that is no longer in the library is
/// still returned, so the composer can say it is missing (sending then fails clearly).
#[tauri::command]
pub async fn get_chat_skill(
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<Option<String>> {
    blocking(&state, move |s| {
        Ok(crate::skills::chat_skill(&*s.db()?, conversation_id)?)
    })
    .await
}

/// The thinking level chosen for a chat, or `null` (Auto, or the default for new chats).
#[tauri::command]
pub async fn get_chat_thinking(
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<Option<dn_core::chat::ThinkingLevel>> {
    blocking(&state, move |s| {
        crate::chat_thinking::read(&*s.db()?, conversation_id)
    })
    .await
}

/// Picks the thinking level for a chat (`null` = none chosen). It applies from the next answer.
#[tauri::command]
pub async fn set_chat_thinking(
    state: AppStateRef<'_>,
    conversation_id: Id,
    level: Option<dn_core::chat::ThinkingLevel>,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        crate::chat_thinking::choose(s, conversation_id, level)
    })
    .await
}

/// Gives a chat another model (#878); the Chat slot stays as it is.
#[tauri::command]
pub async fn set_chat_model(
    state: AppStateRef<'_>,
    conversation_id: Id,
    model: String,
) -> IpcResult<crate::chat::ModelSwitched> {
    blocking(&state, move |s| {
        crate::chat::set_model(s, conversation_id, &model)
    })
    .await
}

/// Picks the skill for a chat (`null` = none). It applies from the next answer on.
#[tauri::command]
pub async fn set_chat_skill(
    state: AppStateRef<'_>,
    conversation_id: Id,
    skill: Option<String>,
) -> IpcResult<()> {
    crate::skills::check_choice(&state.skills, skill.as_deref())?;
    blocking(&state, move |s| {
        let db = s.db()?;
        store::get_conversation(&db, conversation_id)?;
        Ok(crate::skills::set_chat_skill(
            &db,
            conversation_id,
            skill.as_deref(),
        )?)
    })
    .await
}

/// Soft delete: the chat can be restored until the next start (design-system §5 Undo).
#[tauri::command]
pub async fn delete_conversation(state: AppStateRef<'_>, conversation_id: Id) -> IpcResult<()> {
    chat::stop(&state, conversation_id);
    // "Allow for this chat" grants end with the chat.
    if let Some(exec) = &state.executor {
        exec.gate()
            .clear_conversation(&format!("conv:{conversation_id}"));
    }
    state.forget_grants_model(conversation_id);
    blocking(&state, move |s| {
        store::delete_conversation(&*s.db()?, conversation_id)?;
        // Out of the chat search at once, not only when it's purged at the next start.
        crate::knowledge::chat_changed(conversation_id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn restore_conversation(state: AppStateRef<'_>, conversation_id: Id) -> IpcResult<()> {
    blocking(&state, move |s| {
        store::restore_conversation(&*s.db()?, conversation_id)?;
        crate::knowledge::chat_changed(conversation_id);
        Ok(())
    })
    .await
}

/// Deletes an incognito chat for good, with everything it kept: no Undo, nothing left to
/// restore. Any other chat is refused. Run when the person leaves the chat or deletes it.
#[tauri::command]
pub async fn discard_incognito_chat(state: AppStateRef<'_>, conversation_id: Id) -> IpcResult<()> {
    state.inner().discard_incognito(conversation_id).await?;
    crate::knowledge::chat_changed(conversation_id);
    Ok(())
}

/// The blocks of a chat that were already used, so a reloaded chat still shows them as sent.
#[tauri::command]
pub async fn list_block_sends(
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<Vec<crate::blocks::SentBlock>> {
    blocking(&state, move |s| {
        let db = s.db()?;
        crate::blocks::sent_blocks(&db, conversation_id)
    })
    .await
}

#[tauri::command]
pub async fn list_messages(
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<Vec<StoredMessage>> {
    blocking(&state, move |s| s.list_messages(conversation_id)).await
}

/// The chat's running summary, if its earlier messages were summarised for the model
/// (ADR-0020 §3): where the marker goes and the summary word for word (design SummaryMarker).
#[tauri::command]
pub async fn get_chat_summary(
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<Option<chat::SummaryView>> {
    blocking(&state, move |s| {
        Ok(
            dn_store::summary::get(&*s.db()?, conversation_id)?.map(|x| chat::SummaryView {
                first_verbatim: x.first_verbatim,
                text: x.text,
            }),
        )
    })
    .await
}

fn channel_sink(ch: Channel<ChatEvent>) -> impl chat::EventSink {
    move |ev: ChatEvent| {
        // The window may have gone away; the answer is still stored.
        let _ = ch.send(ev);
    }
}

#[tauri::command]
pub async fn send_message(
    state: AppStateRef<'_>,
    conversation_id: Id,
    text: String,
    on_event: Channel<ChatEvent>,
) -> IpcResult<TurnStarted> {
    if text.len() > 200_000 {
        return Err(IpcError::invalid("Message is too long."));
    }
    let sink = channel_sink(on_event);
    blocking(&state, move |s| chat::send(s, conversation_id, text, sink)).await
}

/// The app's repair of lines of a page: a marked user message and an answer like
/// `send_message`, but this one turn has no tools and none of the chat (`ArtifactMode::Repair`),
/// and the request is built from the stored page. The chat is the artifact's own.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn send_repair_message(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
    base_version: u32,
    from: usize,
    to: usize,
    error: String,
    last: Option<String>,
    on_event: Channel<ChatEvent>,
) -> IpcResult<TurnStarted> {
    if error.len() > 20_000 || last.as_ref().is_some_and(|l| l.len() > 20_000) {
        return Err(IpcError::invalid("The error text is too long."));
    }
    let sink = channel_sink(on_event);
    blocking(&state, move |s| {
        chat::send_repair(
            s,
            conversation_id,
            artifact_id,
            base_version,
            from,
            to,
            &error,
            last.as_deref(),
            sink,
        )
    })
    .await
}

/// A click on a block (ADR-0034): the button of a block the assistant showed, or its form with
/// the typed values. What is sent is built from the stored block, never from the window.
#[tauri::command]
pub async fn send_block_action(
    state: AppStateRef<'_>,
    conversation_id: Id,
    message_id: Id,
    call_id: String,
    action: crate::blocks::BlockAction,
    on_event: Channel<ChatEvent>,
) -> IpcResult<TurnStarted> {
    let sink = channel_sink(on_event);
    blocking(&state, move |s| {
        chat::send_block(s, conversation_id, message_id, &call_id, &action, sink)
    })
    .await
}

#[tauri::command]
pub async fn regenerate(
    state: AppStateRef<'_>,
    conversation_id: Id,
    model: Option<String>,
    on_event: Channel<ChatEvent>,
) -> IpcResult<TurnStarted> {
    let sink = channel_sink(on_event);
    blocking(&state, move |s| {
        chat::regenerate(s, conversation_id, model.as_deref(), sink)
    })
    .await
}

/// Edits a sent message and answers it again (ADR-0007 Amendment A).
#[tauri::command]
pub async fn edit_message(
    state: AppStateRef<'_>,
    conversation_id: Id,
    message_id: Id,
    text: String,
    on_event: Channel<ChatEvent>,
) -> IpcResult<TurnStarted> {
    if text.len() > 200_000 {
        return Err(IpcError::invalid("Message is too long."));
    }
    let sink = channel_sink(on_event);
    blocking(&state, move |s| {
        chat::edit(s, conversation_id, message_id, text, sink)
    })
    .await
}

/// Shows another version of a message, with its answers.
#[tauri::command]
pub async fn choose_version(
    state: AppStateRef<'_>,
    conversation_id: Id,
    message_id: Id,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        chat::choose_version(s, conversation_id, message_id)
    })
    .await
}

/// What a chat shows about message versions: on or off, the devices to update first, and
/// the forks made on two devices at the same time.
#[tauri::command]
pub async fn chat_versions(
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<crate::node_host::ChatVersions> {
    blocking(&state, move |s| {
        crate::node_host::chat_versions(&*s.db()?, conversation_id)
            .map_err(|e| IpcError::new("storage", e))
    })
    .await
}

#[tauri::command]
pub async fn stop_generation(state: AppStateRef<'_>, conversation_id: Id) -> IpcResult<bool> {
    Ok(chat::stop(&state, conversation_id))
}

/// Stop everything (#1252): ends every answer and background job and pauses the jobs. The
/// summary says what was stopped and what wasn't.
#[tauri::command]
pub async fn stop_everything(state: AppStateRef<'_>) -> IpcResult<crate::stop_everything::Summary> {
    crate::stop_everything::run(state.inner()).await
}

/// The page's subscription to the menu's **Stop everything** (macOS): each message is a
/// request to run it. A new subscription replaces the old one.
#[tauri::command]
pub async fn stop_everything_watch(
    requests: State<'_, crate::menu::StopRequests>,
    on_request: tauri::ipc::Channel<()>,
) -> IpcResult<()> {
    requests.set(on_request);
    Ok(())
}

/// The page's subscription to the menu's **Close Window** (macOS, ⌘W): each message asks what
/// ⌘W does now. A new subscription replaces the old one.
#[tauri::command]
pub async fn close_window_watch(
    requests: State<'_, crate::menu::CloseRequests>,
    on_request: tauri::ipc::Channel<()>,
) -> IpcResult<()> {
    requests.set(on_request);
    Ok(())
}

/// Closes the window the page is in: what ⌘W does when no artifact tab has the focus.
#[tauri::command]
pub async fn close_window(window: tauri::WebviewWindow) -> IpcResult<()> {
    window.close().map_err(|e| {
        tracing::warn!("closing the window failed: {e}");
        IpcError::new("window", "Couldn't close the window.")
    })
}

/// What Stop everything would stop now, for its button.
#[tauri::command]
pub async fn stop_everything_running(
    state: AppStateRef<'_>,
) -> IpcResult<crate::stop_everything::Running> {
    Ok(crate::stop_everything::running(&state))
}

#[tauri::command]
pub async fn get_settings(state: AppStateRef<'_>) -> IpcResult<Settings> {
    blocking(&state, |s| s.settings()).await
}

#[tauri::command]
pub async fn update_settings(
    state: AppStateRef<'_>,
    mut settings: Settings,
) -> IpcResult<Settings> {
    blocking(&state, move |s| {
        // Servers and tool choices have their own commands; a settings save keeps them.
        settings.keep_managed(s.settings()?);
        s.save_settings(&settings)?;
        s.settings()
    })
    .await
}

/// The catalog after a change the user made (a key saved, a server added). Blocking: asks the
/// keychain, and waits if it shows a prompt, since the user is there to answer it.
pub(crate) fn catalog(s: &AppState) -> IpcResult<ModelCatalog> {
    let settings = s.settings()?;
    let check = KeyCheck::run(&s.keys, models::key_ids(&settings));
    catalog_with(s, &settings, &check)
}

/// The first suitable model fills an empty Chat slot, once (#219): the only usable chat model.
/// With several, the slot stays empty and the chat asks for a choice. Saves and returns the
/// settings when they changed.
pub(crate) fn fill_empty_slots(
    s: &AppState,
    settings: Settings,
    check: &KeyCheck,
) -> IpcResult<Settings> {
    let mut settings = follow_renamed_models(s, settings)?;
    let models = models::catalog(&s.models, s.keys.description, check, &settings).models;
    let chat = crate::settings::only_one(
        models
            .iter()
            .filter(|m| m.available && m.capabilities.contains(&dn_core::model::Capability::Chat))
            .map(|m| m.model_ref.clone())
            .collect(),
    );
    if settings.fill_slot("chat", chat) {
        s.save_settings(&settings)?;
    }
    Ok(settings)
}

/// A found file that is now the catalogue model it matches (#1641) has that model's id. A model chosen under the
/// id an earlier version listed it by (the Chat slot's, or a chat's) is that model now: the slots and the chats
/// move to the new id, so nothing is left pointing at a model that isn't in the list. Saves the settings when a
/// slot changed.
pub(crate) fn follow_renamed_models(s: &AppState, mut settings: Settings) -> IpcResult<Settings> {
    let renamed = s
        .models
        .local
        .as_ref()
        .map(|l| l.renamed_ids())
        .unwrap_or_default();
    if renamed.is_empty() {
        return Ok(settings);
    }
    // The saved settings are read again, so a change made since `settings` was read isn't saved over.
    let mut saved = s.settings()?;
    if apply_renamed_models(&*s.db()?, &mut saved, &renamed)? {
        s.save_settings(&saved)?;
    }
    apply_renamed_models(&*s.db()?, &mut settings, &renamed)?;
    Ok(settings)
}

/// `model` under its current id: a local model an earlier version listed under another id (see
/// [`follow_renamed_models`]) is the model that id became.
pub(crate) fn follow_renamed_ref(
    s: &AppState,
    model: dn_core::model::ModelRef,
) -> dn_core::model::ModelRef {
    use dn_core::model::ModelRef;
    let ModelRef::Local { model_id } = &model else {
        return model;
    };
    let current = s.models.local.as_ref().and_then(|l| {
        l.renamed_ids()
            .into_iter()
            .find_map(|(old, new)| (old == *model_id).then_some(new))
    });
    match current {
        Some(model_id) => ModelRef::Local { model_id },
        None => model,
    }
}

/// Moves the slots in `settings` and the chats from each old model id to its new one (ids without `local:`).
/// Returns whether a slot changed (the settings then need saving).
fn apply_renamed_models(
    conn: &rusqlite::Connection,
    settings: &mut Settings,
    renamed: &[(String, String)],
) -> IpcResult<bool> {
    let mut changed = false;
    for (old, new) in renamed {
        let (old, new) = (format!("local:{old}"), format!("local:{new}"));
        for slot in settings.slots.values_mut().filter(|m| **m == old) {
            *slot = new.clone();
            changed = true;
        }
        store::rename_conversation_model(conn, &old, &new)?;
    }
    Ok(changed)
}

fn catalog_with(s: &AppState, settings: &Settings, check: &KeyCheck) -> IpcResult<ModelCatalog> {
    let settings = fill_empty_slots(s, settings.clone(), check)?;
    let mut c = models::catalog(&s.models, s.keys.description, check, &settings);
    c.chat_model = s
        .agent
        .resolve_model(&settings, &s.models, check)
        .ok()
        .map(|m| m.to_string());
    Ok(c)
}

/// How long the Models list waits for the keychain before it shows with key states
/// "checking". Not a limit on the keychain: the check keeps going and [`check_keys`] gets
/// its answer (a locked keychain may be waiting for the user to unlock it).
const LIST_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// The catalog, never held up by the keychain for more than [`LIST_WAIT`] (#200). If the
/// keychain hasn't answered by then, key states are unknown and `keychain` is `checking`:
/// the UI then calls [`check_keys`].
#[tauri::command]
pub async fn list_models(state: AppStateRef<'_>) -> IpcResult<ModelCatalog> {
    let (settings, pending) = blocking(&state, |s| {
        let settings = s.settings()?;
        let pending = s.key_checks.start(&s.keys, models::key_ids(&settings));
        Ok((settings, pending))
    })
    .await?;
    let check = match tokio::time::timeout(LIST_WAIT, crate::secrets::answer(pending)).await {
        Ok(c) => c,
        Err(_) => Arc::new(KeyCheck::checking()),
    };
    first_listings(state.inner(), &check).await;
    after_first_scan(state.inner()).await;
    blocking(&state, move |s| catalog_with(s, &settings, &check)).await
}

/// The catalog once the keychain has answered, however long that takes (the user may be
/// answering an unlock prompt). Joins a check that is already running.
#[tauri::command]
pub async fn check_keys(state: AppStateRef<'_>) -> IpcResult<ModelCatalog> {
    let (settings, pending) = blocking(&state, |s| {
        let settings = s.settings()?;
        let pending = s.key_checks.start(&s.keys, models::key_ids(&settings));
        Ok((settings, pending))
    })
    .await?;
    let check = crate::secrets::answer(pending).await;
    first_listings(state.inner(), &check).await;
    blocking(&state, move |s| catalog_with(s, &settings, &check)).await
}

/// Starts the first listing of each provider whose key is saved but that has no list yet (a
/// key saved before lists came from the provider, or whose listing failed), at most once per
/// launch, all providers at once. The catalog waits for them no longer than [`LIST_WAIT`]:
/// a listing still running then finishes in the background, and the catalog says it's
/// still listing until the next load.
async fn first_listings(st: &Arc<AppState>, check: &KeyCheck) {
    let running: Vec<_> = models::PROVIDERS
        .iter()
        .filter(|p| check.saved(p.id) && st.models.start_first_listing(p.id))
        .map(|p| {
            let st = Arc::clone(st);
            tauri::async_runtime::spawn(async move {
                if let Err(e) = list_provider_models(&st, p.id, false).await {
                    tracing::warn!("listing {}'s models: {}", p.id, e.message);
                }
            })
        })
        .collect();
    if running.is_empty() {
        return;
    }
    let all = async {
        for r in running {
            let _ = r.await;
        }
    };
    let _ = tokio::time::timeout(LIST_WAIT, all).await;
}

fn known_provider(provider_id: &str) -> IpcResult<()> {
    models::provider(provider_id)
        .map(|_| ())
        .ok_or_else(|| IpcError::invalid("Unknown provider."))
}

#[tauri::command]
pub async fn set_provider_key(
    state: AppStateRef<'_>,
    provider_id: String,
    api_key: String,
) -> IpcResult<ModelCatalog> {
    known_provider(&provider_id)?;
    let key = api_key.trim().to_string();
    if key.is_empty() || key.len() > 4096 || key.chars().any(char::is_whitespace) {
        return Err(IpcError::invalid(
            "Paste the key as one line without spaces.",
        ));
    }
    let id = provider_id.clone();
    blocking(&state, move |s| {
        region_given(&id, &s.settings()?)?;
        s.keys.set(&id, &Secret::new(key))?;
        s.models.invalidate(&id);
        s.models.listing_started(&id);
        Ok(())
    })
    .await?;
    list_provider_models(state.inner(), &provider_id, true).await?;
    blocking(&state, |s| catalog(s)).await
}

/// Gemini's free-tier terms depend on where the person is (#854): its key is saved only
/// once they've said. The warning for elsewhere is confirmed in the UI.
fn region_given(provider_id: &str, settings: &crate::settings::Settings) -> IpcResult<()> {
    if provider_id == "gemini" && settings.gemini_region.is_none() {
        return Err(IpcError::invalid("Say where you are first."));
    }
    Ok(())
}

/// The free-plan presets, in the order they're listed (#854).
#[tauri::command]
pub fn free_plan_presets() -> &'static [dn_providers::presets::Preset] {
    dn_providers::presets::PRESETS
}

/// Where the person said they are, for Gemini's free-tier terms (#854).
#[tauri::command]
pub async fn set_gemini_region(
    state: AppStateRef<'_>,
    region: dn_providers::presets::Region,
) -> IpcResult<ModelCatalog> {
    blocking(&state, move |s| {
        let mut settings = s.settings()?;
        settings.gemini_region = Some(region);
        s.save_settings(&settings)?;
        catalog(s)
    })
    .await
}

/// Tests a saved provider key by listing the provider's models (no tokens spent).
/// Returns how many it lists.
#[tauri::command]
pub async fn check_provider_key(state: AppStateRef<'_>, provider_id: String) -> IpcResult<usize> {
    let def =
        models::provider(&provider_id).ok_or_else(|| IpcError::invalid("Unknown provider."))?;
    let id = provider_id.clone();
    let key = blocking(&state, move |s| Ok(s.keys.get(&id)?)).await?;
    let key = key.ok_or_else(|| IpcError::invalid("Save a key first."))?;
    let adapter = dn_providers::build(
        dn_providers::ProviderConfig::new(&provider_id, def.kind).with_key(key),
    )
    .map_err(|e| IpcError::new("provider_failed", e.to_string()))?;
    let list = adapter.list_models().await.map_err(|e| match e {
        dn_core::CoreError::ModelUnavailable { user_message, .. } => {
            IpcError::new("provider_failed", user_message)
        }
        e => IpcError::new("provider_failed", e.to_string()),
    })?;
    Ok(list.len())
}

/// How long listing a provider's models may take before it counts as failed.
const LISTING_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The longest listing error shown in a provider's row, in characters.
const MAX_LISTING_ERROR: usize = 300;

/// Lists `provider_id`'s chat models with the saved key and keeps them in settings. A
/// failure is recorded for the Models screen (shown with a retry). After a refresh with the
/// same key the last list stays; after a new key (`key_changed`) the old key's list is
/// removed, since it belongs to the other key.
async fn list_provider_models(
    st: &Arc<AppState>,
    provider_id: &str,
    key_changed: bool,
) -> IpcResult<()> {
    let def =
        models::provider(provider_id).ok_or_else(|| IpcError::invalid("Unknown provider."))?;
    let id = provider_id.to_string();
    list_with(
        st,
        provider_id,
        key_changed,
        LISTING_WAIT,
        move |key| async move {
            dn_providers::build(dn_providers::ProviderConfig::new(&id, def.kind).with_key(key))?
                .list_models()
                .await
        },
    )
    .await
}

/// [`list_provider_models`] with the listing call passed in (tests give it failures).
async fn list_with<F, Fut>(
    st: &Arc<AppState>,
    provider_id: &str,
    key_changed: bool,
    wait: std::time::Duration,
    fetch: F,
) -> IpcResult<()>
where
    F: FnOnce(Secret) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<dn_providers::ModelInfo>, dn_core::CoreError>>,
{
    let def =
        models::provider(provider_id).ok_or_else(|| IpcError::invalid("Unknown provider."))?;
    let id = provider_id.to_string();
    let key = blocking_on(st, move |s| Ok(s.keys.get(&id)?)).await?;
    let Some(key) = key else {
        return Ok(());
    };
    let listed = match tokio::time::timeout(wait, fetch(key)).await {
        Err(_) => Err(format!("{} didn't answer in time.", def.name)),
        // The user message only: the developer one can name hosts. Neither holds the key
        // or a request body (`dn_providers::http`).
        Ok(Err(dn_core::CoreError::ModelUnavailable { user_message, .. })) => Err(user_message),
        Ok(Err(e)) => Err(e.to_string()),
        Ok(Ok(list)) => Ok(dn_providers::listing::chat_models(def.kind, list)
            .into_iter()
            .map(|m| m.id)
            .collect::<Vec<_>>()),
    };
    let id = provider_id.to_string();
    let name = def.name;
    blocking_on(st, move |s| {
        match listed {
            Ok(ids) => {
                let mut settings = s.settings()?;
                let named = named_models(s, &settings, &id)?;
                seed_seen(&mut settings, &id, &named);
                note_listed(&mut settings, &id, &ids, &named);
                settings.provider_models.insert(id.clone(), ids);
                s.save_settings(&settings)?;
                s.models.set_listing_error(&id, None);
            }
            Err(e) => {
                if key_changed {
                    let mut settings = s.settings()?;
                    // What was seen is kept before the old key's list goes (#1964).
                    let named = named_models(s, &settings, &id)?;
                    seed_seen(&mut settings, &id, &named);
                    if settings.provider_models.remove(&id).is_some() {
                        s.save_settings(&settings)?;
                    }
                }
                s.models.set_listing_error(
                    &id,
                    Some(shown_error(&format!("Couldn't list {name}'s models: {e}"))),
                );
            }
        }
        Ok(())
    })
    .await
}

/// `e` fit for a row: control characters become spaces and it's cut to
/// [`MAX_LISTING_ERROR`] characters.
fn shown_error(e: &str) -> String {
    let clean: String = e
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.chars().count() <= MAX_LISTING_ERROR {
        return clean;
    }
    let mut cut: String = clean.chars().take(MAX_LISTING_ERROR - 1).collect();
    cut.push('…');
    cut
}

/// Lists a provider's models again (Settings › Models "Refresh", and the retry after a
/// failure).
#[tauri::command]
pub async fn refresh_provider_models(
    state: AppStateRef<'_>,
    provider_id: String,
) -> IpcResult<ModelCatalog> {
    known_provider(&provider_id)?;
    list_provider_models(state.inner(), &provider_id, false).await?;
    blocking(&state, |s| catalog(s)).await
}

/// Removes the key from the key store at once. It is held in memory for
/// [`crate::state::KEY_UNDO_WINDOW`] so [`restore_provider_key`] can undo it.
#[tauri::command]
pub async fn delete_provider_key(
    state: AppStateRef<'_>,
    provider_id: String,
) -> IpcResult<ModelCatalog> {
    known_provider(&provider_id)?;
    blocking(&state, move |s| {
        let secret = s.keys.get(&provider_id)?;
        s.keys.delete(&provider_id)?;
        s.models.invalidate(&provider_id);
        // A slot pointing at this provider would now fail; clear it rather than fall back.
        let mut settings = s.settings()?;
        let prefix = format!("byok:{provider_id}:");
        let cleared: Vec<(String, String)> = settings
            .slots
            .iter()
            .filter(|(_, m)| m.starts_with(&prefix))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        settings.slots.retain(|_, m| !m.starts_with(&prefix));
        // The provider's on/off choices go with its key (#1964); Undo puts them back.
        let choices = ModelChoices::take(&mut settings, &provider_id);
        s.save_settings(&settings)?;
        if let Some(secret) = secret {
            s.remember_removed_key(&provider_id, secret, cleared, choices);
        }
        catalog(s)
    })
    .await
}

#[tauri::command]
pub async fn restore_provider_key(
    state: AppStateRef<'_>,
    provider_id: String,
) -> IpcResult<ModelCatalog> {
    known_provider(&provider_id)?;
    blocking(&state, move |s| {
        let (secret, slots, choices) = s.take_removed_key(&provider_id).ok_or_else(|| {
            IpcError::new(
                "expired",
                "The key can no longer be restored. Paste it again.",
            )
        })?;
        s.keys.set(&provider_id, &secret)?;
        s.models.invalidate(&provider_id);
        let mut settings = s.settings()?;
        for (slot, model) in slots {
            settings.slots.entry(slot).or_insert(model);
        }
        choices.put_back(&mut settings, &provider_id);
        s.save_settings(&settings)?;
        catalog(s)
    })
    .await
}

// ---- tool approvals and outcome-unknown resolution (T-SHELL-04)

/// Subscribes the UI to approval requests and MCP server status; returns the current ones.
#[tauri::command]
pub async fn watch_tools(
    state: AppStateRef<'_>,
    on_event: Channel<ToolEvent>,
) -> IpcResult<ToolSnapshot> {
    Ok(state.watch_tools(Arc::new(move |ev| {
        let _ = on_event.send(ev);
    })))
}

#[tauri::command]
pub async fn respond_approval(
    state: AppStateRef<'_>,
    request_id: Id,
    decision: ApprovalDecision,
) -> IpcResult<()> {
    state.respond_approval(request_id, decision)
}

/// A tool write whose result is not known (crash or stop mid-call).
#[derive(Debug, Serialize)]
pub struct UnknownOutcome {
    pub key: String,
    pub capability_id: String,
    pub arguments: serde_json::Value,
    pub error: Option<String>,
    pub updated_at_ms: i64,
}

/// What the Activity screen shows (#897).
#[derive(Serialize)]
pub struct ActivityView {
    pub entries: Vec<ActivityRow>,
    /// More rows follow the last one.
    pub more: bool,
    pub keep_full_text: bool,
    /// Calls since Almend started that couldn't be listed.
    pub unrecorded: u64,
    /// Calls whose outcome is unknown, waiting for the person's answer.
    pub waiting: u32,
    /// Counts of everything the filter matches, not only the rows shown.
    pub summary: crate::activity_export::Summary,
}

#[derive(Serialize)]
pub struct ActivityRow {
    #[serde(flatten)]
    pub entry: dn_tools::activity::Entry,
    /// The chat's title when the caller was a chat that still exists.
    pub chat_title: Option<String>,
    /// The caller was an incognito chat: its rows go when the chat is left, and an export
    /// never carries them.
    pub incognito: bool,
}

fn activity_error(e: dn_tools::error::ToolError) -> IpcError {
    crate::agent::model_error(dn_core::CoreError::from(e))
}

/// The latest calls shown on screen; the rest is in the exported file.
const ACTIVITY_PAGE: usize = 10;

/// `filter` with the chats whose title matches its search: the search also matches the
/// title, which only the app knows.
fn with_chat_ids(
    s: &AppState,
    mut filter: dn_tools::activity::Filter,
) -> IpcResult<dn_tools::activity::Filter> {
    filter.chat_ids = match filter.text.as_deref().map(str::to_lowercase) {
        Some(t) if !t.is_empty() => store::list_conversations(&*s.db()?)?
            .into_iter()
            .filter(|c| !c.incognito && c.title.to_lowercase().contains(&t))
            .map(|c| c.id.to_string())
            .collect(),
        _ => Vec::new(),
    };
    Ok(filter)
}

/// What the store says about the chat a call came from.
#[derive(Debug, PartialEq, Eq)]
enum Caller {
    /// Not a chat, or a chat that isn't incognito.
    Open,
    /// An incognito chat, also one in the trash waiting for its purge.
    Incognito,
    /// A chat with no row at all.
    Gone,
    /// The lookup failed.
    Unreadable,
}

fn caller_of(db: &rusqlite::Connection, who: &dn_tools::activity::Who) -> Caller {
    // A chat turn always has a chat id (incognito ones too): a row with none came from a run
    // with no chat, so it can't be an incognito chat's.
    let dn_tools::activity::Who::Chat { id: Some(id) } = who else {
        return Caller::Open;
    };
    let Ok(id) = serde_json::from_value::<Id>(serde_json::Value::String(id.clone())) else {
        return Caller::Unreadable;
    };
    match store::is_incognito_chat(db, id) {
        Ok(true) => Caller::Incognito,
        Ok(false) => Caller::Open,
        Err(dn_store::StoreError::NotFound(_)) => Caller::Gone,
        Err(_) => Caller::Unreadable,
    }
}

/// For the list's label.
fn chat_is_incognito(db: &rusqlite::Connection, who: &dn_tools::activity::Who) -> bool {
    caller_of(db, who) == Caller::Incognito
}

/// An export carries a chat's call only when the chat is known not to be incognito. A chat
/// with no row is an ordinary one that was purged (a tombstone says so) or an incognito chat
/// whose purge didn't finish (it leaves no tombstone): only the first is exported. A lookup
/// that fails keeps the row out.
fn exportable(db: &rusqlite::Connection, who: &dn_tools::activity::Who) -> bool {
    match caller_of(db, who) {
        Caller::Open => true,
        Caller::Gone => match who {
            dn_tools::activity::Who::Chat { id: Some(id) } => {
                store::is_purged(db, id).unwrap_or(false)
            }
            _ => false,
        },
        Caller::Incognito | Caller::Unreadable => false,
    }
}

/// The rows as the window gets them: an incognito chat's title never leaves the backend.
fn activity_rows(
    db: &rusqlite::Connection,
    entries: Vec<dn_tools::activity::Entry>,
) -> Vec<ActivityRow> {
    entries
        .into_iter()
        .map(|entry| {
            let incognito = chat_is_incognito(db, &entry.who);
            let chat_title = if incognito {
                None
            } else {
                chat_title_of(db, &entry.who)
            };
            ActivityRow {
                entry,
                chat_title,
                incognito,
            }
        })
        .collect()
}

/// The exported file's text: one line per call, without an incognito chat's.
fn export_text(db: &rusqlite::Connection, rows: &[dn_tools::activity::Entry]) -> String {
    let mut text = String::new();
    for e in rows.iter().filter(|e| exportable(db, &e.who)) {
        text.push_str(&crate::activity_export::line(
            e,
            chat_title_of(db, &e.who).as_deref(),
        ));
        text.push('\n');
    }
    text
}

/// The chat's title when the caller was a chat that still exists.
fn chat_title_of(db: &rusqlite::Connection, who: &dn_tools::activity::Who) -> Option<String> {
    match who {
        dn_tools::activity::Who::Chat { id: Some(id) } => {
            serde_json::from_value::<Id>(serde_json::Value::String(id.clone()))
                .ok()
                .and_then(|id| store::get_conversation(db, id).ok())
                .map(|c| c.title)
        }
        _ => None,
    }
}

#[tauri::command]
pub async fn list_activity(
    state: AppStateRef<'_>,
    filter: dn_tools::activity::Filter,
) -> IpcResult<ActivityView> {
    blocking(&state, move |s| {
        let exec = tools_executor(s)?;
        let filter = with_chat_ids(s, filter)?;
        let mut summary = crate::activity_export::Summary::default();
        exec.activity_for_each(&filter, |e| summary.add(e))
            .map_err(activity_error)?;
        let mut entries = exec
            .activity_list(&filter, ACTIVITY_PAGE + 1)
            .map_err(activity_error)?;
        let more = entries.len() > ACTIVITY_PAGE;
        entries.truncate(ACTIVITY_PAGE);
        let db = s.db()?;
        let entries = activity_rows(&db, entries);
        Ok(ActivityView {
            entries,
            more,
            keep_full_text: exec.activity_keep_full_text().map_err(activity_error)?,
            unrecorded: exec.activity_unrecorded(),
            waiting: exec.waiting_count().map_err(activity_error)?,
            summary: summary.finish(),
        })
    })
    .await
}

/// "Export activity log": every call the filter matches, as a file the person places
/// (JSON Lines). `None` when they cancelled.
#[tauri::command]
pub async fn export_activity(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: AppStateRef<'_>,
    filter: dn_tools::activity::Filter,
) -> IpcResult<Option<String>> {
    let text = blocking(&state, move |s| {
        let exec = tools_executor(s)?;
        let filter = with_chat_ids(s, filter)?;
        let mut rows = Vec::new();
        exec.activity_for_each(&filter, |e| rows.push(e.clone()))
            .map_err(activity_error)?;
        let db = s.db()?;
        let text = export_text(&db, &rows);
        Ok(text)
    })
    .await?;
    let Some(path) = crate::export_file::ask_save_path(
        &app,
        &window,
        "Export activity log",
        "almend-activity.jsonl",
        "JSON Lines",
        &["jsonl"],
    )
    .await?
    else {
        return Ok(None);
    };
    crate::export_file::write_private(&path, text.as_bytes()).map_err(|e| {
        tracing::warn!("activity export: {e}");
        IpcError::new(
            "io",
            "Couldn't save the file. Choose another place and try again.",
        )
    })?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// "Delete activity": every row and the fingerprint key. A paired Node is told to drop its
/// rows too, as soon as it can be reached.
#[tauri::command]
pub async fn delete_activity(state: AppStateRef<'_>) -> IpcResult<()> {
    delete_activity_and_tell_the_node(state.inner()).await
}

pub(crate) async fn delete_activity_and_tell_the_node(state: &Arc<AppState>) -> IpcResult<()> {
    let st = Arc::clone(state);
    tauri::async_runtime::spawn_blocking(move || {
        tools_executor(&st)?
            .delete_activity()
            .map(|_| ())
            .map_err(activity_error)
    })
    .await
    .map_err(|e| IpcError::new("activity", e.to_string()))??;
    crate::node_host::activity_deleted(state);
    Ok(())
}

#[tauri::command]
pub async fn set_activity_full_text(state: AppStateRef<'_>, on: bool) -> IpcResult<()> {
    blocking(&state, move |s| {
        tools_executor(s)?
            .set_activity_keep_full_text(on)
            .map_err(activity_error)
    })
    .await
}

#[tauri::command]
pub async fn list_unknown_outcomes(
    state: AppStateRef<'_>,
    conversation_id: Option<Id>,
) -> IpcResult<Vec<UnknownOutcome>> {
    blocking(&state, move |s| {
        let Some(exec) = &s.executor else {
            return Ok(vec![]);
        };
        let want = conversation_id.map(|c| c.to_string());
        Ok(exec
            .unknown_outcomes()
            .map_err(crate::agent::model_error)?
            .into_iter()
            .filter(|e| want.as_ref().is_none_or(|w| &e.conversation_id == w))
            .map(|e| UnknownOutcome {
                key: e.idempotency_key,
                capability_id: e.capability_id,
                arguments: e.arguments,
                error: e.error,
                updated_at_ms: e.updated_at_ms,
            })
            .collect())
    })
    .await
}

/// The user's answer to "did this go through?".
#[tauri::command]
pub async fn resolve_unknown_outcome(
    state: AppStateRef<'_>,
    key: String,
    happened: bool,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        let exec = s
            .executor
            .as_ref()
            .ok_or_else(|| IpcError::new("unavailable", "Tools are not available."))?;
        let resolution = if happened {
            dn_tools::ledger::Resolution::Happened {
                // Replays of this call return this instead of running it again.
                output: serde_json::json!({
                    "content": [{ "type": "text", "text": "The user confirmed this already happened." }]
                }),
            }
        } else {
            dn_tools::ledger::Resolution::DidNotHappen
        };
        exec.resolve_unknown(&key, &resolution)
            .map_err(crate::agent::model_error)?;
        // If its chat was purged meanwhile, the resolved row has nothing left to protect.
        if let Ok(Some(entry)) = exec.ledger_entry(&key)
            && let Some(conv) = entry.conversation_id.strip_prefix("conv:")
            && conversation_purged(s, conv)
            && let Err(e) = exec.forget_call(&key)
        {
            tracing::warn!("could not clear a resolved tool call: {e}");
        }
        Ok(())
    })
    .await
}

/// "Change answer": the person takes back what they said about a call whose outcome was
/// unknown, so it waits for an answer again. Nothing runs.
#[tauri::command]
pub async fn reopen_unknown_outcome(state: AppStateRef<'_>, key: String) -> IpcResult<()> {
    blocking(&state, move |s| {
        let exec = s
            .executor
            .as_ref()
            .ok_or_else(|| IpcError::new("unavailable", "Tools are not available."))?;
        exec.reopen_unknown(&key).map_err(activity_error)?;
        Ok(())
    })
    .await
}

// ---- artifacts (T-ART-06)

#[tauri::command]
pub async fn list_artifacts(
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<Vec<dn_artifacts::ArtifactSummary>> {
    blocking(&state, move |s| crate::artifacts::list(s, conversation_id)).await
}

#[tauri::command]
pub async fn get_artifact(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
) -> IpcResult<crate::artifacts::ArtifactView> {
    blocking(&state, move |s| {
        crate::artifacts::get(s, conversation_id, artifact_id)
    })
    .await
}

/// "Restore this version": appends a new version (by the user) with `to_version`'s content.
#[tauri::command]
pub async fn rollback_artifact(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
    to_version: u32,
) -> IpcResult<crate::artifacts::ArtifactView> {
    blocking(&state, move |s| {
        crate::artifacts::rollback(s, conversation_id, artifact_id, to_version)
    })
    .await
}

/// Saves the app's repair of a page as a new version, if the latest version is still
/// `base_version` (see [`crate::artifacts::save_repair`]).
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn save_artifact_repair(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
    base_version: u32,
    from: usize,
    to: usize,
    old_text: String,
    new_text: String,
    message_id: Option<Id>,
) -> IpcResult<crate::artifacts::ArtifactView> {
    if old_text.len() > 200_000 || new_text.len() > 200_000 {
        return Err(IpcError::invalid("That text is too long to repair."));
    }
    blocking(&state, move |s| {
        crate::artifacts::save_repair(
            s,
            conversation_id,
            artifact_id,
            base_version,
            from,
            to,
            &old_text,
            &new_text,
            message_id,
        )
    })
    .await
}

/// The Artifacts library page: every artifact of every chat, one filtered and sorted page at a
/// time. The rows carry no contents and no markup.
#[tauri::command]
pub async fn list_all_artifacts(
    state: AppStateRef<'_>,
    query: Option<crate::artifact_library::LibraryQuery>,
) -> IpcResult<crate::artifact_library::LibraryPage> {
    blocking(&state, move |s| {
        let db = s.db()?;
        crate::artifact_library::page(&db, &query.unwrap_or_default())
    })
    .await
}

/// The person's own name for an artifact.
#[tauri::command]
pub async fn rename_artifact(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
    title: String,
) -> IpcResult<dn_artifacts::ArtifactSummary> {
    blocking(&state, move |s| {
        crate::artifacts::rename(s, conversation_id, artifact_id, &title)
    })
    .await
}

/// Deletes an artifact with Undo: hidden at once, gone for good at the next start.
#[tauri::command]
pub async fn delete_artifact(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        crate::artifacts::delete(s, conversation_id, artifact_id)
    })
    .await
}

/// Undo for [`delete_artifact`].
#[tauri::command]
pub async fn restore_artifact(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        crate::artifacts::restore(s, conversation_id, artifact_id)
    })
    .await
}

/// An artifact's permissions, for the pane (ADR-0024 §4).
#[tauri::command]
pub async fn artifact_permissions(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
) -> IpcResult<crate::artifacts::PermissionsView> {
    blocking(&state, move |s| {
        crate::artifacts::permissions(s, conversation_id, artifact_id)
    })
    .await
}

/// The person's answer for one item of an artifact (Allow, Don't allow, Turn off, Undo).
#[tauri::command]
pub async fn artifact_set_grant(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
    capability: dn_core::artifact::ArtifactCapability,
    allowed: bool,
) -> IpcResult<dn_artifacts::Grant> {
    blocking(&state, move |s| {
        crate::artifacts::set_grant(s, conversation_id, artifact_id, capability, allowed)
    })
    .await
}

/// An artifact's allowed sites (ADR-0024 Amendment E).
#[tauri::command]
pub async fn artifact_sites(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
) -> IpcResult<Vec<dn_artifacts::sites::AllowedSite>> {
    blocking(&state, move |s| {
        crate::artifacts::sites(s, conversation_id, artifact_id)
    })
    .await
}

/// Adds a site, after the pane's second step (`understood`). Main webview only.
#[tauri::command]
pub async fn artifact_add_site(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
    site: String,
    understood: bool,
) -> IpcResult<dn_artifacts::sites::AllowedSite> {
    blocking(&state, move |s| {
        crate::artifacts::add_site(s, conversation_id, artifact_id, &site, understood)
    })
    .await
}

/// Removes a site; it stops at once.
#[tauri::command]
pub async fn artifact_remove_site(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
    host: String,
) -> IpcResult<bool> {
    blocking(&state, move |s| {
        crate::artifacts::remove_site(s, conversation_id, artifact_id, &host)
    })
    .await
}

/// "Keep its permissions?": restore (`keep`) or turn off what a model's version paused.
#[tauri::command]
pub async fn artifact_resolve_paused(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
    seen_version: u32,
    keep: bool,
) -> IpcResult<Vec<dn_core::artifact::ArtifactCapability>> {
    blocking(&state, move |s| {
        crate::artifacts::resolve_paused(s, conversation_id, artifact_id, seen_version, keep)
    })
    .await
}

/// Clear storage: everything an artifact stored. It can't be undone; the pane asks first.
#[tauri::command]
pub async fn artifact_clear_storage(
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
) -> IpcResult<usize> {
    blocking(&state, move |s| {
        crate::artifacts::clear_storage(s, conversation_id, artifact_id)
    })
    .await
}

/// Whether `conversation_id` was purged (a soft-deleted chat can still come back).
fn conversation_purged(s: &AppState, conversation_id: &str) -> bool {
    s.db()
        .ok()
        .and_then(|db| store::is_purged(&db, conversation_id).ok())
        .unwrap_or(false)
}

// ---- local models (T-SHELL-07)

fn local(state: &AppState) -> IpcResult<Arc<crate::local::LocalModels>> {
    state.models.local.clone().ok_or_else(|| {
        IpcError::new(
            "unavailable",
            "Local models aren't available in this build.",
        )
    })
}

/// Subscribes to download progress and state changes; returns the current rows.
#[tauri::command]
pub async fn watch_local_models(
    state: AppStateRef<'_>,
    on_event: Channel<crate::local::LocalModelEvent>,
) -> IpcResult<Vec<crate::local::LocalModelRow>> {
    Ok(local(&state)?.watch_and_refresh(Arc::new(move |ev| {
        let _ = on_event.send(ev);
    })))
}

/// What this build knows about Almend's list of blocked models (#1248).
#[tauri::command]
pub async fn denylist_status(state: AppStateRef<'_>) -> IpcResult<crate::denylist::StatusView> {
    Ok(local(&state)?
        .denylist_status()
        .view(&dn_models::denylist::today()))
}

/// The saved "Try this model" result for the model's current file (#1249), if any.
#[tauri::command]
pub async fn model_check_result(
    state: AppStateRef<'_>,
    model_id: String,
) -> IpcResult<Option<crate::model_check::CheckResult>> {
    let local = local(&state)?;
    crate::model_check::result(&state, &local, &model_id)
        .await
        .map_err(IpcError::invalid)
}

/// Runs "Try this model" on a local model. Only when the person chose it; the events say how far
/// it is and how it ended, and a stopped or failed run saves nothing.
#[tauri::command]
pub async fn model_check_start(
    state: AppStateRef<'_>,
    model_id: String,
    on_event: Channel<crate::model_check::CheckEvent>,
) -> IpcResult<()> {
    let local = local(&state)?;
    crate::model_check::start(&state, &local, &model_id, move |ev| {
        let _ = on_event.send(ev);
    })
    .await;
    Ok(())
}

/// Stops the running check; nothing is saved.
#[tauri::command]
pub async fn model_check_stop() -> IpcResult<()> {
    crate::model_check::stop();
    Ok(())
}

/// Deletes the saved result of the model's current file.
#[tauri::command]
pub async fn model_check_delete(state: AppStateRef<'_>, model_id: String) -> IpcResult<()> {
    let local = local(&state)?;
    crate::model_check::delete(&state, &local, &model_id)
        .await
        .map_err(IpcError::invalid)
}

/// Starts or resumes a catalogue download (resumable, SHA-256 verified).
#[tauri::command]
pub async fn download_model(state: AppStateRef<'_>, model_id: String) -> IpcResult<()> {
    local(&state)?
        .download(&model_id)
        .map_err(IpcError::invalid)
}

/// Pauses a download; the partial file is kept and resumed by the next download.
#[tauri::command]
pub async fn pause_download(state: AppStateRef<'_>, model_id: String) -> IpcResult<()> {
    local(&state)?.pause(&model_id);
    Ok(())
}

/// How long a removed local model can still be restored (#176). A little longer than the
/// 10 s Undo on the toast, so a click at the last moment still lands.
pub const LOCAL_REMOVE_UNDO: std::time::Duration = std::time::Duration::from_secs(12);

/// Removes a downloaded model with Undo (#176). At once: the model is no longer offered or
/// loaded, and every task it was the model for is emptied (the task then asks for a choice
/// instead of quietly using another model). When the undo window ends, its files are deleted
/// (everything Almend wrote for it, nothing else). Refused, with a user message and nothing
/// changed, for Hugging Face cache models and a folder the user chose (the row's
/// `remove_blocked` says why). Row updates arrive through `watch_local_models`.
#[tauri::command]
pub async fn remove_local_model(state: AppStateRef<'_>, model_id: String) -> IpcResult<()> {
    let id = model_id.clone();
    let token = blocking(&state, move |s| begin_local_removal(s, &id)).await?;
    let st = Arc::clone(state.inner());
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(LOCAL_REMOVE_UNDO).await;
        finish_local_removal(&st, &model_id, token).await;
    });
    Ok(())
}

/// Undo for [`remove_local_model`]: the model is offered again and its tasks come back.
#[tauri::command]
pub async fn undo_remove_local_model(state: AppStateRef<'_>, model_id: String) -> IpcResult<()> {
    blocking(&state, move |s| undo_local_removal(s, &model_id)).await
}

/// Where a Hugging Face cache model is used right now, for the bin's dialog: loaded in memory,
/// and which tasks (as Settings names them) have it chosen.
#[derive(Clone, Debug, serde::Serialize)]
pub struct LocalModelUse {
    pub loaded: bool,
    pub tasks: Vec<String>,
}

#[tauri::command]
pub async fn local_model_use(state: AppStateRef<'_>, model_id: String) -> IpcResult<LocalModelUse> {
    let local = local(&state)?;
    let loaded = local.is_loaded(&model_id).await;
    let model_ref = format!("local:{model_id}");
    let settings = state.settings()?;
    let tasks = crate::settings::SLOTS
        .iter()
        .filter(|i| i.shown && settings.slots.get(i.slot_id) == Some(&model_ref))
        .map(|i| i.label.to_string())
        .collect();
    Ok(LocalModelUse { loaded, tasks })
}

/// "Stop using in Almend" (ADR-0027): the model leaves the lists, the chat model menu and the
/// tasks that used it (they ask for a choice, never switch quietly), and stays hidden after a
/// restart. Its file isn't touched. Refused, with nothing changed, while a reply uses it.
/// Returns the key "Use again" takes.
#[tauri::command]
pub async fn stop_using_local_model(state: AppStateRef<'_>, model_id: String) -> IpcResult<String> {
    let local = local(&state)?;
    let key = local
        .stop_using(&model_id)
        .await
        .map_err(crate::agent::model_error)?;
    let id = model_id.clone();
    if let Err(e) = blocking(&state, move |s| clear_model_slots(s, &id).map(|_| ())).await {
        // Not hidden either: the screen never says more than what was saved.
        let _ = local.use_again(&key);
        return Err(e);
    }
    Ok(key)
}

/// Cache models the person stopped using that are still in the cache ("Use again").
#[tauri::command]
pub async fn list_hidden_local_models(
    state: AppStateRef<'_>,
) -> IpcResult<Vec<crate::hidden_models::HiddenModel>> {
    Ok(local(&state)?.hidden_models())
}

#[tauri::command]
pub async fn use_local_model_again(state: AppStateRef<'_>, key: String) -> IpcResult<()> {
    local(&state)?
        .use_again(&key)
        .map_err(crate::agent::model_error)
}

/// What deleting a cache model's files would do: the files, the folder, the space freed, and a
/// one-time token that `delete_cache_local_model` needs.
#[tauri::command]
pub async fn preview_cache_removal(
    state: AppStateRef<'_>,
    model_id: String,
) -> IpcResult<crate::local::CacheRemovalView> {
    let local = local(&state)?;
    blocking(&state, move |_| {
        local
            .cache_removal_preview(&model_id)
            .map_err(crate::agent::model_error)
    })
    .await
}

/// "Delete the file too": deletes a Hugging Face cache model's own files (ADR-0027), exactly
/// the plan `preview_cache_removal` showed (its one-time `token`; refused when the token is
/// unknown, used, expired or the files changed). Only this explicit call deletes; nothing is deleted when anything about the files is unexpected.
/// Tasks that used the model ask for a choice. Says what was freed, or exactly what failed.
#[tauri::command]
pub async fn delete_cache_local_model(
    state: AppStateRef<'_>,
    model_id: String,
    token: String,
) -> IpcResult<crate::local::CacheDeleted> {
    let local = local(&state)?;
    let result = local.delete_cache_model(&model_id, &token).await;
    if !local.is_external(&model_id) {
        let id = model_id.clone();
        if let Err(e) = blocking(&state, move |s| clear_model_slots(s, &id).map(|_| ())).await {
            tracing::warn!(
                "delete {model_id}: could not empty its tasks: {}",
                e.message
            );
        }
    }
    result.map_err(crate::agent::model_error)
}

/// The model's tasks, emptied and remembered for Undo; then the model is marked removed.
pub(crate) fn begin_local_removal(s: &AppState, model_id: &str) -> IpcResult<u64> {
    let local = local_models(s)?;
    let token = local
        .begin_remove(model_id)
        .map_err(crate::agent::model_error)?;
    let cleared = clear_model_slots(s, model_id);
    match cleared {
        Ok(cleared) => {
            // Someone who removes the search model has chosen not to have it: the Getting ready
            // screen doesn't download it again on the next start (#1667).
            if model_id == crate::knowledge::DEFAULT_EMBED_MODEL
                && let Err(e) = crate::knowledge::skip_setup(s)
            {
                local.undo_remove(model_id);
                return Err(IpcError::new("knowledge", e));
            }
            s.remember_local_removal(model_id, cleared);
            Ok(token)
        }
        Err(e) => {
            local.undo_remove(model_id);
            Err(e)
        }
    }
}

/// The tasks that use `model_id` are emptied (an emptied task is never filled again on its own,
/// #219: it asks for a choice instead of quietly using another model). Returns what was emptied.
fn clear_model_slots(s: &AppState, model_id: &str) -> IpcResult<Vec<(String, String)>> {
    let model_ref = format!("local:{model_id}");
    let mut settings = s.settings()?;
    let cleared: Vec<(String, String)> = settings
        .slots
        .iter()
        .filter(|(_, m)| **m == model_ref)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if !cleared.is_empty() {
        settings.slots.retain(|_, m| *m != model_ref);
        for (slot, _) in &cleared {
            settings.slots_filled.insert(slot.clone());
        }
        s.save_settings(&settings)?;
    }
    Ok(cleared)
}

pub(crate) fn undo_local_removal(s: &AppState, model_id: &str) -> IpcResult<()> {
    let local = local_models(s)?;
    if !local.undo_remove(model_id) {
        return Err(IpcError::new(
            "expired",
            "The model was already removed. Download it again to use it.",
        ));
    }
    restore_slots(s, s.take_local_removal(model_id))
}

/// A task emptied by the removal gets its model back, unless one was chosen meanwhile.
fn restore_slots(s: &AppState, slots: Vec<(String, String)>) -> IpcResult<()> {
    if slots.is_empty() {
        return Ok(());
    }
    let mut settings = s.settings()?;
    for (slot, model) in slots {
        settings.slots.entry(slot).or_insert(model);
    }
    s.save_settings(&settings)
}

/// The end of the undo window: deletes the files. If that fails, nothing was deleted, so
/// the tasks get the model back and its row says why.
pub(crate) async fn finish_local_removal(st: &Arc<AppState>, model_id: &str, token: u64) {
    let Ok(local) = local_models(st) else { return };
    match local.finish_remove(model_id, token).await {
        Some(Ok(())) => {
            st.take_local_removal(model_id);
        }
        Some(Err(_)) => {
            let slots = st.take_local_removal(model_id);
            if let Err(e) = restore_slots(st, slots) {
                tracing::warn!(
                    "remove {model_id}: could not restore its tasks: {}",
                    e.message
                );
            }
        }
        None => {}
    }
}

/// The one-time tool-call check for a local chat model with "unknown" tool support
/// (T-INF-26). Sends one tiny request with one tool to the local model; the result is stored
/// as "checked" and the row updates through `watch_local_models`.
#[tauri::command]
pub async fn check_model_tools(
    state: AppStateRef<'_>,
    model_id: String,
) -> IpcResult<dn_models::kind::TraitsView> {
    let local = local(&state)?;
    local
        .check_tools(&model_id)
        .await
        .map_err(crate::agent::model_error)
}

/// Cancels a catalogue download and deletes its partial file (#176).
#[tauri::command]
pub async fn cancel_download(state: AppStateRef<'_>, model_id: String) -> IpcResult<()> {
    let local = local(&state)?;
    local
        .cancel_download(&model_id)
        .await
        .map_err(crate::agent::model_error)
}

// ---- MCP servers screen (T-SHELL-08)

fn tools_executor(s: &AppState) -> IpcResult<Arc<dn_tools::Executor>> {
    s.executor
        .clone()
        .ok_or_else(|| IpcError::new("unavailable", "Tools are not available."))
}

#[tauri::command]
pub async fn list_mcp_servers(state: AppStateRef<'_>) -> IpcResult<crate::mcp::ServersView> {
    blocking(&state, |s| s.mcp_servers_view()).await
}

/// What each connected sandboxed server tried to reach and was refused (for its row's details).
#[tauri::command]
pub async fn mcp_sandbox_activity(
    state: AppStateRef<'_>,
) -> IpcResult<Vec<crate::mcp::SandboxActivity>> {
    Ok(state.inner().mcp_sandbox_activity().await)
}

/// Opens the system folder picker for a sandboxed server's "Folders it may read". The path
/// is the person's pick, but it is not a trust boundary: the page can send any string to
/// `save_mcp_server`, which checks and resolves every folder itself (and the app checks again
/// when the server starts). `None` when the person closes the picker.
#[tauri::command]
pub async fn pick_mcp_folder(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> IpcResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Choose a folder the tool server may read")
        .set_parent(&window)
        .pick_folder(move |picked| {
            let _ = tx.send(picked);
        });
    let picked = rx.await.map_err(|_| {
        IpcError::new(
            "internal",
            "The folder picker closed unexpectedly. Try again.",
        )
    })?;
    match picked {
        None => Ok(None),
        Some(p) => p
            .into_path()
            .map(|path| Some(path.to_string_lossy().into_owned()))
            .map_err(|_| IpcError::invalid("That isn't a folder on this computer.")),
    }
}

/// Adds a server (`editing: null`) or saves changes to one, then (re)connects it.
#[tauri::command]
pub async fn save_mcp_server(
    state: AppStateRef<'_>,
    input: crate::mcp::ServerInput,
    editing: Option<String>,
) -> IpcResult<crate::mcp::ServersView> {
    let st = Arc::clone(state.inner());
    let exec = tools_executor(&st)?;
    // An edit stops the server first: a call still running would otherwise return after a
    // move removed what came from it (ADR-0022). It connects again below, as saved, or as
    // it was when the save is refused.
    let before = match &editing {
        Some(id) => {
            let id = id.clone();
            let old = blocking(&state, move |s| s.mcp_server(&id)).await?;
            exec.remove_server(&old.id).await;
            Some(old)
        }
        None => None,
    };
    let saved = blocking(&state, move |s| {
        s.save_mcp_server(&input, editing.as_deref())
    })
    .await;
    let cfg = match (saved, before) {
        (Ok(cfg), _) => cfg,
        (Err(e), Some(old)) => {
            let (st, exec) = (Arc::clone(&st), Arc::clone(&exec));
            let epoch = st.mcp_epoch_now();
            tauri::async_runtime::spawn(async move {
                st.connect_mcp_server(&exec, old, epoch).await;
            });
            return Err(e);
        }
        (Err(e), None) => return Err(e),
    };
    let epoch = st.mcp_epoch_now();
    tauri::async_runtime::spawn(async move {
        st.connect_mcp_server(&exec, cfg, epoch).await;
    });
    blocking(&state, |s| s.mcp_servers_view()).await
}

/// Stops the server and deletes it with its secrets and sign-in, at once. For
/// [`crate::state::KEY_UNDO_WINDOW`] [`restore_mcp_server`] can put it back (#189).
#[tauri::command]
pub async fn remove_mcp_server(
    state: AppStateRef<'_>,
    server_id: String,
) -> IpcResult<crate::mcp::ServersView> {
    if let Some(exec) = &state.executor {
        exec.remove_server(&server_id).await;
    }
    blocking(&state, move |s| s.remove_mcp_server_for_undo(&server_id)).await?;
    blocking(&state, |s| s.mcp_servers_view()).await
}

/// Undo of [`remove_mcp_server`]: puts the server back as it was and connects it.
#[tauri::command]
pub async fn restore_mcp_server(
    state: AppStateRef<'_>,
    server_id: String,
) -> IpcResult<crate::mcp::ServersView> {
    let cfg = blocking(&state, move |s| s.restore_mcp_server_config(&server_id)).await?;
    let st = Arc::clone(state.inner());
    let exec = tools_executor(&st)?;
    let epoch = st.mcp_epoch_now();
    tauri::async_runtime::spawn(async move {
        st.connect_mcp_server(&exec, cfg, epoch).await;
    });
    blocking(&state, |s| s.mcp_servers_view()).await
}

/// Settings › Tools › Connect (ADR-0018): the reviewed services and whether each is added.
#[tauri::command]
pub async fn connect_catalogue(state: AppStateRef<'_>) -> IpcResult<crate::connect::ConnectView> {
    blocking(&state, |s| s.connect_view()).await
}

/// Adds a catalogue entry as an ordinary tool server and connects it; sign-in follows with
/// [`sign_in_mcp_server`].
#[tauri::command]
pub async fn connect_service(
    state: AppStateRef<'_>,
    entry_id: String,
) -> IpcResult<crate::connect::ConnectView> {
    let cat = crate::connect::load().map_err(|e| crate::connect::unavailable(&e))?;
    let cfg = {
        let st = Arc::clone(state.inner());
        let cat = cat.clone();
        tauri::async_runtime::spawn_blocking(move || st.connect_entry(&cat, &entry_id))
            .await
            .map_err(|_| IpcError::new("internal", "Something went wrong. Try again."))??
    };
    let st = Arc::clone(state.inner());
    let exec = tools_executor(&st)?;
    let epoch = st.mcp_epoch_now();
    tauri::async_runtime::spawn(async move {
        st.connect_mcp_server(&exec, cfg, epoch).await;
    });
    blocking(&state, |s| s.connect_view()).await
}

/// Adds a catalogue entry that signs in with the person's own app (#478): the pasted app,
/// or `None` for the app already set up for its provider. Sign-in follows with
/// [`sign_in_mcp_server`].
#[tauri::command]
pub async fn connect_own_app(
    state: AppStateRef<'_>,
    entry_id: String,
    app: Option<crate::connect::OwnAppInput>,
) -> IpcResult<crate::connect::ConnectView> {
    let cat = crate::connect::load().map_err(|e| crate::connect::unavailable(&e))?;
    let cfg = {
        let st = Arc::clone(state.inner());
        let cat = cat.clone();
        tauri::async_runtime::spawn_blocking(move || st.connect_own_app(&cat, &entry_id, app))
            .await
            .map_err(|_| IpcError::new("internal", "Something went wrong. Try again."))??
    };
    let st = Arc::clone(state.inner());
    let exec = tools_executor(&st)?;
    let epoch = st.mcp_epoch_now();
    tauri::async_runtime::spawn(async move {
        st.connect_mcp_server(&exec, cfg, epoch).await;
    });
    blocking(&state, |s| s.connect_view()).await
}

#[tauri::command]
pub async fn reconnect_mcp_server(state: AppStateRef<'_>, server_id: String) -> IpcResult<()> {
    let cfg = blocking(&state, move |s| s.mcp_server(&server_id)).await?;
    let st = Arc::clone(state.inner());
    let exec = tools_executor(&st)?;
    let epoch = st.mcp_epoch_now();
    st.connect_mcp_server(&exec, cfg, epoch).await;
    Ok(())
}

/// Deletes the server's stored OAuth tokens and stops it; it then needs a new sign-in.
#[tauri::command]
pub async fn sign_out_mcp_server(
    state: AppStateRef<'_>,
    server_id: String,
) -> IpcResult<crate::mcp::ServersView> {
    // Stopped first: a call still running would otherwise return after the purge.
    if let Some(exec) = &state.executor {
        exec.remove_server(&server_id).await;
    }
    let id = server_id.clone();
    let cfg = blocking(&state, move |s| s.sign_out_mcp_server(&id)).await?;
    state.set_mcp_status(crate::state::McpServerStatus {
        server_id: cfg.id.clone(),
        name: cfg.display_name.clone().unwrap_or_else(|| cfg.id.clone()),
        state: "needs_auth",
        message: Some("Signed out. Sign in to use this server's tools.".into()),
        tools: 0,
        review: 0,
        revision: 0,
    });
    blocking(&state, |s| s.mcp_servers_view()).await
}

/// How long sign-in waits for the browser to come back.
const SIGN_IN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Signs in to an OAuth server: opens the server's sign-in page in the system browser
/// (from Rust; the webview can't open URLs) and waits for the redirect on a loopback port.
#[tauri::command]
pub async fn sign_in_mcp_server(
    app: tauri::AppHandle,
    state: AppStateRef<'_>,
    server_id: String,
) -> IpcResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let id = server_id.clone();
    let cfg = blocking(&state, move |s| s.mcp_server(&id)).await?;
    if crate::mcp::oauth_id(&cfg).is_none() {
        return Err(IpcError::invalid("This server doesn't use sign-in."));
    }
    let st = Arc::clone(state.inner());
    let exec = tools_executor(&st)?;
    let name = cfg.display_name.clone().unwrap_or_else(|| cfg.id.clone());
    let set = |state: &'static str, message: Option<String>| {
        st.set_mcp_status(crate::state::McpServerStatus {
            server_id: cfg.id.clone(),
            name: name.clone(),
            state,
            message,
            tools: 0,
            review: 0,
            revision: 0,
        })
    };
    set(
        "signing_in",
        Some("Finish signing in in your browser.".into()),
    );
    let result = async {
        let redirect = dn_tools::LoopbackRedirect::bind().await.map_err(|e| {
            tracing::warn!("oauth loopback: {e}");
            IpcError::new("unavailable", "Couldn't start sign-in. Try again.")
        })?;
        let oauth = dn_tools::OAuthManager::new(st.mcp_secret_store());
        let pending = oauth
            .begin(&cfg, redirect.redirect_uri())
            .await
            .map_err(|e| {
                tracing::warn!("oauth begin for `{}`: {e}", cfg.id);
                IpcError::new(
                    "sign_in",
                    e.person_message.unwrap_or_else(|| {
                        "The server didn't offer a way to sign in. Check its address, then try \
                         again."
                            .into()
                    }),
                )
            })?;
        let url = pending.authorize_url().to_owned();
        if !crate::mcp::safe_sign_in_url(&url) {
            tracing::warn!("refusing to open a non-https sign-in URL for `{}`", cfg.id);
            return Err(IpcError::new(
                "sign_in",
                "The server's sign-in page isn't a secure (https) address, so Almend didn't open it.",
            ));
        }
        app.opener().open_url(url, None::<&str>).map_err(|e| {
            tracing::warn!("could not open the browser: {e}");
            IpcError::new("unavailable", "Couldn't open your browser.")
        })?;
        let state = pending.state().ok_or_else(|| {
            tracing::warn!("sign-in URL for `{}` has no state", cfg.id);
            IpcError::new("sign_in", "Sign-in couldn't start safely. Try again.")
        })?;
        let callback = redirect
            .wait_timeout(&state, SIGN_IN_TIMEOUT)
            .await
            .map_err(|_| IpcError::new("timeout", "Sign-in took too long. Try again."))?;
        pending.complete(&callback).await.map_err(|e| {
            tracing::warn!("oauth complete for `{}`: {e}", cfg.id);
            IpcError::new(
                "sign_in",
                e.person_message
                    .unwrap_or_else(|| "Sign-in didn't finish. Try again.".into()),
            )
        })?;
        // The token is for the server as it was when sign-in started. If it was removed or
        // changed meanwhile, throw the token away instead of connecting.
        let expected = cfg.clone();
        let st2 = Arc::clone(&st);
        let still_same = tauri::async_runtime::spawn_blocking(move || st2.keep_sign_in_for(&expected))
        .await
        .map_err(|_| IpcError::new("internal", "Something went wrong. Try again."))??;
        if !still_same {
            return Err(IpcError::new(
                "changed",
                "The server was changed or removed while you were signing in, so that sign-in was discarded.",
            ));
        }
        Ok(())
    }
    .await;
    match result {
        Ok(()) => {
            let epoch = st.mcp_epoch_now();
            st.connect_mcp_server(&exec, cfg.clone(), epoch).await;
            Ok(())
        }
        Err(e) => {
            // A server removed meanwhile (or while the browser was open: Connect's Cancel)
            // gets no status back.
            let id = cfg.id.clone();
            let still_saved = blocking(&state, move |s| Ok(s.mcp_server(&id).is_ok()))
                .await
                .unwrap_or(false);
            if e.code != "changed" && still_saved {
                set("needs_auth", Some(e.message.clone()));
            }
            Err(e)
        }
    }
}

// ---- each server's tools (T-SHELL-11)

#[tauri::command]
pub async fn list_mcp_tools(
    state: AppStateRef<'_>,
    server_id: String,
) -> IpcResult<crate::tool_review::ServerToolsView> {
    blocking(&state, move |s| s.mcp_tools_view(&server_id)).await
}

/// Saves the user's choice for one tool ("always ask", "off", ...) and applies it now.
#[tauri::command]
pub async fn set_mcp_tool_choice(
    state: AppStateRef<'_>,
    server_id: String,
    tool: String,
    choice: crate::tool_review::ToolChoice,
) -> IpcResult<crate::tool_review::ServerToolsView> {
    blocking(&state, move |s| {
        s.set_mcp_tool_choice(&server_id, &tool, choice)
    })
    .await
}

/// Allows (or stops allowing) a service's content to go to cloud chat models (#478).
#[tauri::command]
pub async fn set_cloud_consent(
    state: AppStateRef<'_>,
    server_id: String,
    allowed: bool,
) -> IpcResult<crate::mcp::CloudConsentView> {
    blocking(&state, move |s| s.set_cloud_consent(&server_id, allowed)).await
}

/// Marks a tool "always ask first", or takes the person's own mark off (#330).
#[tauri::command]
pub async fn set_mcp_tool_always_ask(
    state: AppStateRef<'_>,
    server_id: String,
    tool: String,
    on: bool,
) -> IpcResult<crate::tool_review::ServerToolsView> {
    blocking(&state, move |s| {
        s.set_mcp_tool_always_ask(&server_id, &tool, on)
    })
    .await
}

/// Marks new or changed tools as reviewed, so they follow their usual approval again.
#[tauri::command]
pub async fn mark_mcp_tools_reviewed(
    state: AppStateRef<'_>,
    server_id: String,
    tools: Vec<crate::tool_review::Reviewed>,
) -> IpcResult<crate::tool_review::ServerToolsView> {
    blocking(&state, move |s| {
        s.mark_mcp_tools_reviewed(&server_id, &tools)
    })
    .await
}

// ---- links (T-SHELL-09, #2033)

/// Opens a link from an answer or other outside content in the system browser after a
/// native confirmation that shows the site. Returns whether it was opened (false: the user
/// chose Cancel).
#[tauri::command]
pub async fn open_link(app: tauri::AppHandle, url: String) -> IpcResult<bool> {
    open_from(&app, crate::links::Caller::Content, &url).await
}

/// Opens an address from one of the app's own buttons: at once when it is on the trusted
/// list (`links::TRUSTED_HOSTS`), otherwise after the same confirmation as `open_link`.
#[tauri::command]
pub async fn open_trusted_link(app: tauri::AppHandle, url: String) -> IpcResult<bool> {
    open_from(&app, crate::links::Caller::AppButton, &url).await
}

async fn open_from(
    app: &tauri::AppHandle,
    caller: crate::links::Caller,
    url: &str,
) -> IpcResult<bool> {
    let u = crate::links::check_link(url).map_err(|r| IpcError::invalid(r.0))?;
    if crate::links::opens_without_asking(caller, &u) {
        open_in_browser(app, &u)?;
        return Ok(true);
    }
    confirm_and_open(app, u).await
}

async fn confirm_and_open(app: &tauri::AppHandle, u: url::Url) -> IpcResult<bool> {
    use tauri::Manager;
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app
        .dialog()
        .message(crate::links::confirm_text(&u))
        .title("Open link?");
    // Attached to the main window, so it can't be mistaken for another app's prompt.
    if let Some(w) = app.get_webview_window("main") {
        dialog = dialog.parent(&w);
    }
    dialog
        .kind(MessageDialogKind::Info)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Open in browser".into(),
            "Cancel".into(),
        ))
        .show(move |ok| {
            let _ = tx.send(ok);
        });
    if !rx.await.unwrap_or(false) {
        return Ok(false);
    }
    open_in_browser(app, &u)?;
    Ok(true)
}

/// Hands a checked address to the system browser. The error isn't logged: it can quote the
/// address, and a subscription page's address carries a sign-in token.
pub(crate) fn open_in_browser(app: &tauri::AppHandle, u: &url::Url) -> IpcResult<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(u.as_str(), None::<&str>)
        .map_err(|_| {
            tracing::warn!("could not open the browser");
            IpcError::new("unavailable", "Couldn't open your browser.")
        })
}

// ---- add a model from Hugging Face (T-INF-10)

fn local_models(s: &AppState) -> IpcResult<Arc<crate::local::LocalModels>> {
    s.models.local.clone().ok_or_else(|| {
        IpcError::new(
            "unavailable",
            "Local models aren't available in this build.",
        )
    })
}

#[tauri::command]
pub async fn hub_search(
    state: AppStateRef<'_>,
    text: String,
    sort: dn_models::hub::SearchSort,
    cursor: Option<String>,
) -> IpcResult<dn_models::hub::SearchPage> {
    // This machine's memory picks the recommended chat model; a build without local models
    // has no local downloads to recommend one for.
    let (hub, total_ram) = blocking(&state, |s| {
        let ram = s.models.local.as_ref().map_or(0, |l| l.machine().total_ram);
        crate::hub::client(&s.keys).map(|h| (h, ram))
    })
    .await?;
    crate::hub::search(&hub, &text, sort, cursor.as_deref(), total_ram).await
}

#[tauri::command]
pub async fn hub_repo(state: AppStateRef<'_>, repo: String) -> IpcResult<crate::hub::RepoView> {
    let hub = blocking(&state, |s| crate::hub::client(&s.keys)).await?;
    let local = local_models(&state)?;
    crate::hub::repo(&hub, &local, &state.hub_pulls, &repo).await
}

/// Downloads one quantisation (verified, resumable) and lists it as a local model.
#[tauri::command]
pub async fn hub_pull(
    state: AppStateRef<'_>,
    repo: String,
    sha: String,
    variant: String,
    on_event: Channel<crate::hub::PullEvent>,
) -> IpcResult<String> {
    let hub = blocking(&state, |s| crate::hub::client(&s.keys)).await?;
    let local = local_models(&state)?;
    let pulls = Arc::clone(&state.hub_pulls);
    crate::hub::pull(hub, local, pulls, repo, sha, variant, move |p| {
        let _ = on_event.send(crate::hub::PullEvent::Progress(p));
    })
    .await
}

/// Progress of the running downloads of `repo` at `sha`, by variant name (for a screen
/// that came back while they run).
#[tauri::command]
pub async fn hub_pull_status(
    state: AppStateRef<'_>,
    repo: String,
    sha: String,
    variants: Vec<String>,
) -> IpcResult<std::collections::BTreeMap<String, dn_models::hub::PullProgress>> {
    Ok(variants
        .into_iter()
        .filter_map(|v| {
            let p = state
                .hub_pulls
                .progress_of(&crate::hub::pull_key(&repo, &sha, &v))?;
            Some((v, p))
        })
        .collect())
}

/// Stops a running download; the partial file stays and a new download resumes it.
#[tauri::command]
pub async fn hub_cancel(
    state: AppStateRef<'_>,
    repo: String,
    sha: String,
    variant: String,
) -> IpcResult<bool> {
    Ok(state
        .hub_pulls
        .cancel(&crate::hub::pull_key(&repo, &sha, &variant)))
}

/// Whether a Hugging Face token is saved (never the token itself).
#[tauri::command]
pub async fn hf_token_status(state: AppStateRef<'_>) -> IpcResult<bool> {
    blocking(&state, |s| {
        Ok(s.keys.has(dn_models::hub::HF_TOKEN_SECRET)?)
    })
    .await
}

/// Saves the Hugging Face token (for gated models) in the system keychain.
#[tauri::command]
pub async fn set_hf_token(state: AppStateRef<'_>, token: String) -> IpcResult<bool> {
    let token = token.trim().to_string();
    if token.is_empty() || token.len() > 512 || token.chars().any(char::is_whitespace) {
        return Err(IpcError::invalid(
            "Paste the token as one line without spaces.",
        ));
    }
    blocking(&state, move |s| {
        s.keys
            .set(dn_models::hub::HF_TOKEN_SECRET, &Secret::new(token))?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn delete_hf_token(state: AppStateRef<'_>) -> IpcResult<bool> {
    blocking(&state, |s| {
        s.keys.delete(dn_models::hub::HF_TOKEN_SECRET)?;
        Ok(false)
    })
    .await
}

// ---- almend://models/add links (T-INF-12)

/// The add-model screen subscribes to links from the OS; returns one that arrived first.
#[tauri::command]
pub async fn watch_add_links(
    state: AppStateRef<'_>,
    on_event: Channel<dn_models::link::AddModelLink>,
) -> IpcResult<Option<dn_models::link::AddModelLink>> {
    Ok(state
        .add_links
        .watch(Arc::new(move |l| on_event.send(l).is_ok())))
}

/// The link's confirmation was closed: the next link may open it again.
#[tauri::command]
pub async fn add_link_done(state: AppStateRef<'_>) -> IpcResult<()> {
    state.add_links.done();
    Ok(())
}

/// What a link asks for, resolved for the confirmation screen (no download).
#[tauri::command]
pub async fn hub_resolve_link(
    state: AppStateRef<'_>,
    link: dn_models::link::AddModelLink,
) -> IpcResult<crate::hub::RepoView> {
    let hub = blocking(&state, |s| crate::hub::client(&s.keys)).await?;
    let local = local_models(&state)?;
    crate::hub::resolve_link(&hub, &local, &state.hub_pulls, &link).await
}

#[cfg(test)]
mod tests {
    fn entry_of(who: dn_tools::activity::Who, title: &str) -> dn_tools::activity::Entry {
        dn_tools::activity::Entry {
            id: 1,
            at_ms: 1_767_225_600_000,
            source: "local".into(),
            capability_id: "mcp.s.t".into(),
            title: title.into(),
            server_id: "s".into(),
            risk: "Read".into(),
            who,
            approval: None,
            outcome: dn_tools::activity::Outcome::Done,
            reason: None,
            arguments: Some("{}".into()),
            fingerprint: None,
            output: None,
            output_fingerprint: None,
            via_device: None,
            settle_key: None,
            confirmed: false,
            answered_at_ms: None,
            origins: Default::default(),
        }
    }

    fn chat_who(id: impl ToString) -> dn_tools::activity::Who {
        dn_tools::activity::Who::Chat {
            id: Some(id.to_string()),
        }
    }

    #[test]
    fn an_export_keeps_out_incognito_chats_trashed_ones_and_unfinished_purges() {
        let st = AppState::in_memory().unwrap();
        let c = &*st.db().unwrap();
        let open = store::create_conversation_with(c, "open", None, false).unwrap();
        let hidden = store::create_conversation_with(c, "hidden", None, true).unwrap();
        let trashed = store::create_conversation_with(c, "trashed", None, true).unwrap();
        store::delete_conversation(c, trashed.id).unwrap();
        assert!(exportable(c, &chat_who(open.id)));
        assert!(!exportable(c, &chat_who(hidden.id)));
        assert!(chat_is_incognito(c, &chat_who(hidden.id)));
        // In the trash and waiting for its purge: still incognito.
        assert!(!exportable(c, &chat_who(trashed.id)));
        assert!(chat_is_incognito(c, &chat_who(trashed.id)));
        // No row and no tombstone: an incognito purge that didn't finish. Kept out, not labelled.
        let unfinished = Id::new();
        assert!(!exportable(c, &chat_who(unfinished)));
        assert!(!chat_is_incognito(c, &chat_who(unfinished)));
        // An ordinary chat that was purged leaves a tombstone: its rows may be exported.
        let purged = store::create_conversation_with(c, "purged", None, false).unwrap();
        store::delete_conversation(c, purged.id).unwrap();
        store::purge_deleted(c, i64::MAX).unwrap();
        assert!(exportable(c, &chat_who(purged.id)));
        // A run with no chat has nothing to hide.
        assert!(exportable(c, &dn_tools::activity::Who::Chat { id: None }));
        // A lookup that fails keeps the row out (and isn't labelled).
        c.execute_batch("ALTER TABLE store_conversations RENAME TO store_conversations_x")
            .unwrap();
        assert_eq!(caller_of(c, &chat_who(open.id)), Caller::Unreadable);
        assert!(!exportable(c, &chat_who(open.id)));
        assert!(!chat_is_incognito(c, &chat_who(open.id)));
    }

    #[test]
    fn the_exported_text_has_no_incognito_call_and_the_list_never_gets_its_chat_title() {
        let st = AppState::in_memory().unwrap();
        let c = &*st.db().unwrap();
        let open = store::create_conversation_with(c, "Tax return", None, false).unwrap();
        let hidden = store::create_conversation_with(c, "Secret plan", None, true).unwrap();
        let rows = vec![
            entry_of(chat_who(open.id), "open-call"),
            entry_of(chat_who(hidden.id), "hidden-call"),
        ];
        let text = export_text(c, &rows);
        assert!(text.contains("open-call") && text.contains("Tax return"));
        assert!(!text.contains("hidden-call") && !text.contains("Secret plan"));
        assert_eq!(text.lines().count(), 1);
        let shown = activity_rows(c, rows);
        assert_eq!(shown[0].chat_title.as_deref(), Some("Tax return"));
        assert!(!shown[0].incognito);
        assert!(shown[1].incognito);
        assert_eq!(shown[1].chat_title, None);
    }

    #[test]
    fn the_export_has_no_result_for_a_service_with_a_data_rule_and_no_incognito_row_at_all() {
        use dn_core::origin::{OriginId, Origins, Stamp};
        use dn_tools::activity::{self, Filter, NewEntry, Outcome};
        let st = AppState::in_memory().unwrap();
        let c = &*st.db().unwrap();
        activity::set_keep_full_text(c, true).unwrap();
        let open = store::create_conversation_with(c, "Open", None, false).unwrap();
        let hidden = store::create_conversation_with(c, "Hidden", None, true).unwrap();
        let new = |who, title: &str, origins| NewEntry {
            capability_id: "mcp.s.t".into(),
            title: title.into(),
            server_id: "s".into(),
            risk: Some(dn_core::capability::RiskTier::Read),
            who,
            approval: None,
            outcome: Outcome::Done,
            reason: None,
            arguments: serde_json::json!({}),
            origins,
            via_device: None,
            ledger_key: None,
            output: Some(serde_json::json!("the result text")),
        };
        let ruled = Origins::one(
            OriginId::new("mcp:gmail").unwrap(),
            Stamp {
                generation: 1,
                first_at_ms: 5,
            },
        );
        activity::record(
            c,
            &new(chat_who(open.id), "plain", Origins::new()),
            10,
            None,
        )
        .unwrap();
        activity::record(c, &new(chat_who(open.id), "ruled", ruled), 11, None).unwrap();
        activity::record(
            c,
            &new(chat_who(hidden.id), "hidden", Origins::new()),
            12,
            None,
        )
        .unwrap();
        let rows = activity::list(c, &Filter::default(), 10).unwrap();
        let text = export_text(c, &rows);
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2, "the incognito call is not in the file");
        for l in &lines {
            match l["tool"].as_str().unwrap() {
                "plain" => assert_eq!(l["output"], "\"the result text\""),
                "ruled" => assert!(l["output"].is_null(), "a data rule keeps its content out"),
                other => panic!("unexpected {other}"),
            }
        }
        assert!(!text.contains("hidden"));
    }

    #[test]
    fn each_way_an_unload_can_fail_has_a_code_and_a_plain_message() {
        use crate::local::UnloadError;
        let e = unload_error(UnloadError::Busy {
            name: "Qwen".into(),
        });
        assert_eq!(e.code, "busy");
        assert!(e.message.contains("Qwen") && e.message.contains("Stop the answer"));
        let e = unload_error(UnloadError::Loading);
        assert_eq!(e.code, "loading");
        assert_eq!(
            e.message,
            "A model is loading or unloading. Try again in a moment."
        );
        let e = unload_error(UnloadError::NotLoaded);
        assert_eq!(
            (e.code, e.message.as_str()),
            ("not_loaded", "That model isn't loaded.")
        );
    }

    #[test]
    fn the_title_search_matches_ordinary_chats_and_never_an_incognito_ones() {
        let st = AppState::in_memory().unwrap();
        let (open, hidden) = {
            let c = &*st.db().unwrap();
            (
                store::create_conversation_with(c, "Budget plan", None, false).unwrap(),
                store::create_conversation_with(c, "Budget secret", None, true).unwrap(),
            )
        };
        let filter = dn_tools::activity::Filter {
            text: Some("budget".into()),
            ..Default::default()
        };
        let out = with_chat_ids(&st, filter).unwrap();
        assert_eq!(out.chat_ids, vec![open.id.to_string()]);
        assert!(!out.chat_ids.contains(&hidden.id.to_string()));
    }

    #[test]
    fn a_gemini_key_needs_a_region_first() {
        use crate::settings::Settings;
        use dn_providers::presets::Region;
        let mut s = Settings::default();
        assert_eq!(
            super::region_given("gemini", &s).unwrap_err().message,
            "Say where you are first."
        );
        assert!(super::region_given("openai", &s).is_ok());
        s.gemini_region = Some(Region::Elsewhere);
        assert!(super::region_given("gemini", &s).is_ok());
    }

    use super::*;
    use dn_core::Id;

    fn listed_state(list: &[&str]) -> Arc<AppState> {
        let st = Arc::new(AppState::in_memory().unwrap());
        st.keys.set("openai", &Secret::new("x")).unwrap();
        let mut settings = st.settings().unwrap();
        settings.provider_models.insert(
            "openai".into(),
            list.iter().map(|m| m.to_string()).collect(),
        );
        st.save_settings(&settings).unwrap();
        st
    }

    fn info(id: &str) -> dn_providers::ModelInfo {
        dn_providers::ModelInfo {
            id: id.into(),
            display_name: None,
            context_window: None,
            methods: vec![],
            tool_calls: None,
            embedding: None,
            vision: None,
            runs_remotely: None,
            thinking_levels: vec![],
        }
    }

    fn rejected(user: &str) -> dn_core::CoreError {
        dn_core::CoreError::ModelUnavailable {
            user_message: user.into(),
            developer_message: "openai: HTTP 401, request req_1".into(),
            recovery: vec![],
        }
    }

    const WAIT: std::time::Duration = std::time::Duration::from_millis(200);

    fn row_error(st: &AppState) -> Option<String> {
        let c = catalog(st).unwrap();
        c.providers
            .into_iter()
            .find(|p| p.id == "openai")
            .unwrap()
            .models_error
    }

    /// A refresh that fails (401, network, timeout) shows why in the row and keeps the
    /// list, which belongs to the same key.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_refresh_shows_why_and_keeps_the_same_keys_list() {
        let cases: Vec<(dn_core::CoreError, &str)> = vec![
            (
                rejected("The API key for openai was rejected. Add a valid key."),
                "Couldn't list OpenAI's models: The API key for openai was rejected. Add a valid key.",
            ),
            (
                rejected("Couldn't reach openai. Check your connection or the endpoint URL."),
                "Couldn't list OpenAI's models: Couldn't reach openai. Check your connection or the endpoint URL.",
            ),
        ];
        for (err, shown) in cases {
            let st = listed_state(&["gpt-5.2"]);
            list_with(&st, "openai", false, WAIT, |_| async { Err(err) })
                .await
                .unwrap();
            assert_eq!(row_error(&st).as_deref(), Some(shown));
            assert_eq!(
                st.settings().unwrap().provider_models["openai"],
                ["gpt-5.2"]
            );
        }
        let st = listed_state(&["gpt-5.2"]);
        list_with(&st, "openai", false, WAIT, |_| std::future::pending())
            .await
            .unwrap();
        assert_eq!(
            row_error(&st).as_deref(),
            Some("Couldn't list OpenAI's models: OpenAI didn't answer in time.")
        );
        // A later success clears the error and replaces the list.
        list_with(&st, "openai", false, WAIT, |_| async {
            Ok(vec![info("gpt-6"), info("whisper-1")])
        })
        .await
        .unwrap();
        assert_eq!(row_error(&st), None);
        assert_eq!(st.settings().unwrap().provider_models["openai"], ["gpt-6"]);
    }

    /// A new key that fails to list doesn't leave the old key's models selectable.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_key_that_fails_to_list_removes_the_old_keys_list() {
        let st = listed_state(&["gpt-5.2"]);
        list_with(&st, "openai", true, WAIT, |_| async {
            Err(rejected(
                "The API key for openai was rejected. Add a valid key.",
            ))
        })
        .await
        .unwrap();
        assert!(
            !st.settings()
                .unwrap()
                .provider_models
                .contains_key("openai")
        );
        let c = catalog(&st).unwrap();
        assert!(
            !c.models
                .iter()
                .any(|m| m.model_ref == "byok:openai:gpt-5.2")
        );
        assert!(row_error(&st).is_some());
    }

    /// A long or multi-line error from a provider is cut to fit its row.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_listing_error_is_bounded() {
        let st = listed_state(&[]);
        let long = format!("bad\nline {}", "x".repeat(1000));
        list_with(&st, "openai", false, WAIT, |_| async move {
            Err(rejected(&long))
        })
        .await
        .unwrap();
        let e = row_error(&st).unwrap();
        assert_eq!(e.chars().count(), MAX_LISTING_ERROR);
        assert!(e.ends_with('…') && !e.contains('\n'));
    }

    fn off_list(st: &AppState) -> Vec<String> {
        st.settings().unwrap().models_off.into_iter().collect()
    }

    async fn list_ok(st: &Arc<AppState>, ids: &'static [&'static str]) {
        list_with(st, "openai", false, WAIT, move |_| async move {
            Ok(ids.iter().map(|m| info(m)).collect())
        })
        .await
        .unwrap();
    }

    /// #1964, upgrade with the list cached: every model already listed stays on, dated ones
    /// included; only a dated version new to the list starts off. A dated version whose model
    /// isn't listed stays on. The catalog says which are off and groups the dated ones.
    #[tokio::test(flavor = "multi_thread")]
    async fn upgrade_with_a_cached_list_keeps_every_model_on() {
        let st = listed_state(&["gpt-4.1", "gpt-4.1-2025-04-14"]);
        list_ok(
            &st,
            &[
                "gpt-4.1",
                "gpt-4.1-2025-04-14",
                "gpt-4.1-2025-09-01",
                "gpt-5-2025-08-07",
            ],
        )
        .await;
        assert_eq!(off_list(&st), ["byok:openai:gpt-4.1-2025-09-01"]);
        let c = catalog(&st).unwrap();
        let row = |r: &str| c.models.iter().find(|m| m.model_ref == r).unwrap();
        let new = row("byok:openai:gpt-4.1-2025-09-01");
        assert!(new.off && !new.available);
        assert_eq!(new.note.as_deref(), Some("Turned off"));
        assert_eq!(new.dated_of.as_deref(), Some("byok:openai:gpt-4.1"));
        assert!(row("byok:openai:gpt-4.1-2025-04-14").available);
        assert_eq!(row("byok:openai:gpt-5-2025-08-07").dated_of, None);
    }

    /// #1964, upgrade with nothing cached: a dated version a chat or task names counts as
    /// seen and stays on; other dated versions start off.
    #[tokio::test(flavor = "multi_thread")]
    async fn upgrade_with_no_list_keeps_the_models_chats_and_tasks_name_on() {
        let st = listed_state(&[]);
        {
            let db = st.db().unwrap();
            let c = dn_store::chat::create_conversation(&db, "a").unwrap();
            dn_store::chat::set_conversation_model(&db, c.id, "byok:openai:o3-2025-04-16").unwrap();
        }
        let mut s = st.settings().unwrap();
        s.slots
            .insert("fast".into(), "byok:openai:gpt-4.1-2025-04-14".into());
        st.save_settings(&s).unwrap();
        list_ok(
            &st,
            &[
                "gpt-4.1",
                "gpt-4.1-2025-04-14",
                "gpt-4.1-2025-09-01",
                "o3",
                "o3-2025-04-16",
            ],
        )
        .await;
        assert_eq!(off_list(&st), ["byok:openai:gpt-4.1-2025-09-01"]);
    }

    /// #1964: a new key whose listing fails drops the old key's list, but not what was seen
    /// or switched: the next good listing turns nothing off that was on, and a dated version
    /// the person turned on stays on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_key_change_with_a_failed_listing_forgets_no_choice() {
        let st = listed_state(&["gpt-4.1"]);
        list_ok(&st, &["gpt-4.1", "gpt-4.1-2025-04-14"]).await;
        assert_eq!(off_list(&st), ["byok:openai:gpt-4.1-2025-04-14"]);
        let mut s = st.settings().unwrap();
        s.models_off.clear(); // turned on by hand
        st.save_settings(&s).unwrap();
        list_with(&st, "openai", true, WAIT, |_| async {
            Err(rejected(
                "The API key for openai was rejected. Add a valid key.",
            ))
        })
        .await
        .unwrap();
        assert!(
            !st.settings()
                .unwrap()
                .provider_models
                .contains_key("openai")
        );
        list_ok(&st, &["gpt-4.1", "gpt-4.1-2025-04-14"]).await;
        assert!(off_list(&st).is_empty(), "{:?}", off_list(&st));
    }

    /// #1964: a model missing from one listing and back in the next is as the person left
    /// it: on stays on, off stays off.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_model_that_leaves_the_list_and_returns_keeps_its_choice() {
        let st = listed_state(&[
            "gpt-4.1",
            "gpt-4.1-2025-04-14",
            "gpt-4o",
            "gpt-4o-2024-08-06",
        ]);
        let mut s = st.settings().unwrap();
        s.models_off.insert("byok:openai:gpt-4o".into());
        st.save_settings(&s).unwrap();
        list_ok(&st, &["gpt-4.1", "gpt-4o"]).await;
        assert_eq!(off_list(&st), ["byok:openai:gpt-4o"]);
        list_ok(
            &st,
            &[
                "gpt-4.1",
                "gpt-4.1-2025-04-14",
                "gpt-4o",
                "gpt-4o-2024-08-06",
            ],
        )
        .await;
        assert_eq!(off_list(&st), ["byok:openai:gpt-4o"]);
    }

    /// #1964: only a listed model (or one already off) can be switched; removing the key
    /// takes the provider's choices and Undo puts them back; Search the web survives off and
    /// on.
    #[tokio::test(flavor = "multi_thread")]
    async fn switching_is_bounded_to_listed_models_and_goes_with_the_key() {
        let st = listed_state(&["gpt-4.1"]);
        let mut s = st.settings().unwrap();
        s.native_web_search.insert("byok:openai:gpt-4.1".into());
        st.save_settings(&s).unwrap();
        assert!(switch_models(&st, &["byok:openai:gpt-9-unlisted"], false).is_err());
        switch_models(&st, &["byok:openai:gpt-4.1"], false).unwrap();
        switch_models(&st, &["byok:openai:gpt-4.1"], true).unwrap();
        switch_models(&st, &["byok:openai:gpt-4.1"], false).unwrap();
        assert!(
            st.settings()
                .unwrap()
                .native_web_search
                .contains("byok:openai:gpt-4.1"),
            "Search the web is kept while the model is off"
        );
        let mut s = st.settings().unwrap();
        let taken = ModelChoices::take(&mut s, "openai");
        assert!(s.models_off.is_empty());
        taken.put_back(&mut s, "openai");
        assert_eq!(
            s.models_off.into_iter().collect::<Vec<_>>(),
            ["byok:openai:gpt-4.1"]
        );
    }

    /// #1964: a model turned off is refused where it's still named, saying how to fix it,
    /// and a settings save from the screen keeps the choice.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_turned_off_model_is_refused_and_kept_off() {
        let st = listed_state(&["gpt-4.1"]);
        let mut s = st.settings().unwrap();
        s.models_off.insert("byok:openai:gpt-4.1".into());
        st.save_settings(&s).unwrap();
        let model: dn_core::model::ModelRef = "byok:openai:gpt-4.1".parse().unwrap();
        let keys = crate::models::provider_keys(&st.keys);
        let n = st.models.not_offered(&model, &keys).unwrap();
        assert!(n.message.contains("gpt-4.1 is turned off"), "{}", n.message);
        let mut from_screen = Settings::default();
        from_screen.keep_managed(st.settings().unwrap());
        assert!(from_screen.models_off.contains("byok:openai:gpt-4.1"));
    }

    fn chat_entry(id: &str) -> dn_models::CatalogEntry {
        dn_models::CatalogEntry {
            recommended: None,
            effective_context: None,
            sampling: None,
            id: id.into(),
            name: format!("Model {id}"),
            repo: "o/r".into(),
            revision: "x".into(),
            file: format!("{id}.gguf"),
            size: 5,
            sha256: "aa".into(),
            quant: "Q4_K_M".into(),
            params_b: 0.1,
            capabilities: vec![dn_core::model::Capability::Chat],
            license: "mit".into(),
            notes: String::new(),
            tool_support: None,
            template_sha256: None,
            tokenizer_sha256: None,
            load: None,
            upstream: None,
        }
    }

    /// Stopping use of (or deleting) a model empties only its own tasks, and an emptied task is
    /// never filled again on its own: it asks for a choice (no silent switch).
    #[test]
    fn emptying_a_models_tasks_leaves_the_others_and_marks_them_chosen() {
        let st = AppState::in_memory().unwrap();
        let mut settings = st.settings().unwrap();
        settings.slots.insert("chat".into(), "local:m".into());
        settings.slots.insert("fast".into(), "local:other".into());
        st.save_settings(&settings).unwrap();
        let cleared = clear_model_slots(&st, "m").unwrap();
        assert_eq!(cleared, [("chat".to_string(), "local:m".to_string())]);
        let after = st.settings().unwrap();
        assert_eq!(after.slots.get("chat"), None);
        assert_eq!(
            after.slots.get("fast").map(String::as_str),
            Some("local:other")
        );
        assert!(
            after.slots_filled.contains("chat"),
            "not filled again on its own"
        );
        assert!(clear_model_slots(&st, "m").unwrap().is_empty());
    }

    /// Removing the Chat model empties the task at once, Undo puts it back, and once the
    /// window ends the task asks for a choice instead of quietly using the other model (#176).
    #[tokio::test(flavor = "multi_thread")]
    async fn removing_a_tasks_model_empties_the_task_and_undo_restores_it() {
        let dir = std::env::temp_dir().join(format!("dn-cmd-remove-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        for id in ["m", "other"] {
            std::fs::write(dir.join(format!("{id}.gguf")), b"12345").unwrap();
            std::fs::write(dir.join(format!("{id}.gguf.sha256")), "aa").unwrap();
        }
        let mut local = crate::local::LocalModels::new(
            dir.clone(),
            dn_models::Catalog {
                version: 1,
                models: vec![chat_entry("m"), chat_entry("other")],
            },
            dn_models::Machine::cpu_only(16 << 30),
        );
        local.set_owns_dir(true);
        let mut s = AppState::in_memory().unwrap();
        s.models.local = Some(Arc::new(local));
        let st = Arc::new(s);
        let mut settings = st.settings().unwrap();
        settings.slots.insert("chat".into(), "local:m".into());
        st.save_settings(&settings).unwrap();
        let chat = |st: &AppState| st.settings().unwrap().slots.get("chat").cloned();

        // Remove, then Undo: the task has its model again and nothing was deleted.
        begin_local_removal(&st, "m").unwrap();
        assert_eq!(chat(&st), None);
        undo_local_removal(&st, "m").unwrap();
        assert_eq!(chat(&st).as_deref(), Some("local:m"));
        assert!(dir.join("m.gguf").exists());

        // Remove and let the window end: the file is gone and the task stays empty.
        let token = begin_local_removal(&st, "m").unwrap();
        finish_local_removal(&st, "m", token).await;
        assert!(!dir.join("m.gguf").exists());
        assert_eq!(chat(&st), None);
        let err = undo_local_removal(&st, "m").unwrap_err();
        assert_eq!(err.code, "expired");

        // The other chat model is never used on its own: the next turn asks for a choice.
        let conv = st.create_conversation().unwrap();
        let err = crate::chat::send(&st, conv.id, "hi".into(), |_: crate::chat::ChatEvent| {})
            .unwrap_err();
        assert_eq!(err.code, "model_choice_required", "{}", err.message);
        assert_eq!(chat(&st), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Removing the search model is a choice: the Getting ready screen doesn't bring it back.
    #[test]
    fn removing_the_search_model_counts_as_skipping_its_download() {
        let dir = std::env::temp_dir().join(format!("dn-cmd-remove-embed-{}", Id::new()));
        let catalog = dn_models::Catalog::builtin();
        let e = catalog.get(crate::knowledge::DEFAULT_EMBED_MODEL).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let f = std::fs::File::create(dir.join(&e.file)).unwrap();
        f.set_len(e.size).unwrap();
        std::fs::write(dir.join(format!("{}.sha256", e.file)), &e.sha256).unwrap();
        let mut local = crate::local::LocalModels::new(
            dir.clone(),
            catalog,
            dn_models::Machine::cpu_only(16 << 30),
        );
        local.set_owns_dir(true);
        let mut s = AppState::in_memory().unwrap();
        s.models.local = Some(Arc::new(local));
        assert!(!crate::knowledge::status(&s).unwrap().setup, "it is there");
        begin_local_removal(&s, crate::knowledge::DEFAULT_EMBED_MODEL).unwrap();
        let status = crate::knowledge::status(&s).unwrap();
        assert!(!status.setup, "no screen, no download on the next start");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1664: a file in the Hugging Face cache that is one of Almend's models got that model's id, so what an
    /// earlier version saved under the old id (the Chat slot, a chat's model) was left pointing at nothing.
    #[test]
    fn a_model_chosen_under_its_old_id_follows_it_to_the_new_one() {
        let st = AppState::in_memory().unwrap();
        let old = "hfcache/Qwen/Qwen3-30B-A3B-GGUF/Qwen3-30B-A3B-Q4_K_M";
        let new = "qwen3-30b-a3b-q4_k_m";
        let conn = st.db().unwrap();
        let mine = store::create_conversation(&conn, "mine").unwrap();
        let other = store::create_conversation(&conn, "other").unwrap();
        store::set_conversation_model(&conn, mine.id, &format!("local:{old}")).unwrap();
        store::set_conversation_model(&conn, other.id, "byok:anthropic:claude-haiku-5-5").unwrap();
        let mut settings = Settings::default();
        settings.slots.insert("chat".into(), format!("local:{old}"));
        settings
            .slots
            .insert("fast".into(), "local:something-else".into());

        let renamed = [(old.to_string(), new.to_string())];
        assert!(apply_renamed_models(&conn, &mut settings, &renamed).unwrap());

        assert_eq!(settings.slots["chat"], format!("local:{new}"));
        assert_eq!(settings.slots["fast"], "local:something-else");
        let model = |id| store::get_conversation(&conn, id).unwrap().model;
        assert_eq!(
            model(mine.id).as_deref(),
            Some(format!("local:{new}").as_str())
        );
        assert_eq!(
            model(other.id).as_deref(),
            Some("byok:anthropic:claude-haiku-5-5")
        );
        // Nothing left to move: the settings aren't saved again.
        assert!(!apply_renamed_models(&conn, &mut settings, &renamed).unwrap());
    }
}

/// What this build includes, so the UI shows only the screens it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BuildFeatures {
    /// The paid features: the Node and this computer's link to it, the Node role and
    /// Settings › Plan. A build without them hides those screens.
    pub paid: bool,
}

#[tauri::command]
pub fn build_features() -> BuildFeatures {
    BuildFeatures {
        paid: cfg!(feature = "commercial"),
    }
}

/// Where the first-run tour stands (design: FirstRunGuide).
#[tauri::command]
pub fn get_tour(state: AppStateRef<'_>) -> IpcResult<crate::settings::TourState> {
    let db = state.db()?;
    crate::settings::load_tour(&db).map_err(IpcError::from)
}

/// Saves where the tour stands. A step it doesn't have is refused.
#[tauri::command]
pub fn set_tour(
    state: AppStateRef<'_>,
    tour: crate::settings::TourState,
) -> IpcResult<crate::settings::TourState> {
    let db = state.db()?;
    crate::settings::save_tour(&db, &tour).map_err(IpcError::from)?;
    Ok(tour)
}

/// How much a model reads at once, and who said so (ADR-0020 §2.1, design ContextSize).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelContext {
    pub tokens: Option<u32>,
    pub source: Option<dn_core::chat::LimitSource>,
}

/// A provider's or server's model: local models report the size they were loaded with,
/// and asking would load the weights.
fn remote_ref(model_ref: &str) -> IpcResult<dn_core::model::ModelRef> {
    let m: dn_core::model::ModelRef = model_ref
        .parse()
        .map_err(|_| IpcError::invalid(format!("`{model_ref}` isn't a model.")))?;
    match m {
        dn_core::model::ModelRef::Byok { .. } | dn_core::model::ModelRef::Remote { .. } => Ok(m),
        _ => Err(IpcError::invalid(
            "Only a provider's or server's model has a context size to set.",
        )),
    }
}

/// What Almend knows about `model`'s size: from the provider or server, its table of
/// published sizes, or the person. Blocking: may read a key and ask the provider.
fn model_context_of(s: &AppState, model: &dn_core::model::ModelRef) -> IpcResult<ModelContext> {
    let backend = s
        .models
        .get(model, &s.keys)
        .map_err(crate::agent::model_error)?;
    let size = s.settings()?.context_sizes.get(&model.to_string()).copied();
    let sized = dn_runtime::WithUserSize {
        inner: backend,
        size,
    };
    let l = tauri::async_runtime::block_on(dn_core::chat::ChatModel::limits(&sized, model));
    Ok(ModelContext {
        tokens: l.context_tokens,
        source: l.source,
    })
}

#[tauri::command]
pub async fn model_context(state: AppStateRef<'_>, model_ref: String) -> IpcResult<ModelContext> {
    let model = remote_ref(&model_ref)?;
    blocking(&state, move |s| model_context_of(s, &model)).await
}

/// A provider's on/off choices (#1964), taken with its key and put back by Undo.
#[derive(Default)]
pub struct ModelChoices {
    off: Vec<String>,
    seen: Option<std::collections::BTreeSet<String>>,
}

impl ModelChoices {
    fn take(settings: &mut Settings, provider_id: &str) -> Self {
        let prefix = format!("byok:{provider_id}:");
        let off = settings
            .models_off
            .iter()
            .filter(|r| r.starts_with(&prefix))
            .cloned()
            .collect::<Vec<_>>();
        settings.models_off.retain(|r| !r.starts_with(&prefix));
        Self {
            off,
            seen: settings.models_seen.remove(provider_id),
        }
    }

    fn put_back(self, settings: &mut Settings, provider_id: &str) {
        settings.models_off.extend(self.off);
        if let Some(seen) = self.seen {
            settings.models_seen.insert(provider_id.to_string(), seen);
        }
    }
}

/// The model ids of `provider_id` that a chat or a task slot names.
fn named_models(
    s: &AppState,
    settings: &Settings,
    provider_id: &str,
) -> IpcResult<std::collections::BTreeSet<String>> {
    let prefix = format!("byok:{provider_id}:");
    let chats = dn_store::chat::model_uses(&*s.db()?)?;
    Ok(chats
        .keys()
        .chain(settings.slots.values())
        .filter_map(|r| r.strip_prefix(&prefix))
        .map(str::to_string)
        .collect())
}

/// Before the first listing that keeps track (an upgrade, #1964): what the provider listed
/// last and what chats and tasks name count as seen, so none of them starts off. A provider
/// never listed and named nowhere starts with nothing seen.
fn seed_seen(
    settings: &mut Settings,
    provider_id: &str,
    named: &std::collections::BTreeSet<String>,
) {
    if settings.models_seen.contains_key(provider_id) {
        return;
    }
    let mut seen: std::collections::BTreeSet<String> = named.clone();
    seen.extend(
        settings
            .provider_models
            .get(provider_id)
            .into_iter()
            .flatten()
            .cloned(),
    );
    if !seen.is_empty() {
        settings.models_seen.insert(provider_id.to_string(), seen);
    }
}

/// A successful listing (#1964): a dated version never seen before, whose model is listed
/// too, starts off; everything listed is then seen. A model that leaves the list keeps its
/// choice while it's in the seen set, so if it comes back it's as the person left it. The
/// seen set is bounded by [`crate::settings::MAX_MODELS_SEEN`], and models turned off are
/// kept only while seen.
fn note_listed(
    settings: &mut Settings,
    provider_id: &str,
    listed: &[String],
    named: &std::collections::BTreeSet<String>,
) {
    let seen = settings
        .models_seen
        .entry(provider_id.to_string())
        .or_default();
    for m in new_dated_versions(seen, listed) {
        settings
            .models_off
            .insert(format!("byok:{provider_id}:{m}"));
    }
    seen.extend(listed.iter().cloned());
    let prefix = format!("byok:{provider_id}:");
    if seen.len() > crate::settings::MAX_MODELS_SEEN {
        let off = &settings.models_off;
        seen.retain(|m| {
            listed.contains(m) || named.contains(m) || off.contains(&format!("{prefix}{m}"))
        });
    }
    let seen = seen.clone();
    settings
        .models_off
        .retain(|r| r.strip_prefix(&prefix).is_none_or(|m| seen.contains(m)));
}

/// The dated versions in `listed` that start off: never seen, and their model is listed too.
fn new_dated_versions<'a>(
    seen: &std::collections::BTreeSet<String>,
    listed: &'a [String],
) -> Vec<&'a str> {
    listed
        .iter()
        .filter(|m| !seen.contains(*m))
        .filter(|m| {
            dn_providers::listing::dated_alias(m).is_some_and(|a| listed.iter().any(|l| l == a))
        })
        .map(String::as_str)
        .collect()
}

/// Turns provider models on or off (#1964). Off: not offered anywhere a model is chosen, and
/// refused where a chat or task still names it; nothing is switched to another model.
#[tauri::command]
pub async fn set_models_on(
    state: AppStateRef<'_>,
    model_refs: Vec<String>,
    on: bool,
) -> IpcResult<()> {
    let mut refs = Vec::with_capacity(model_refs.len());
    for r in &model_refs {
        let model: dn_core::model::ModelRef = r
            .parse()
            .map_err(|_| IpcError::invalid(format!("`{r}` isn't a model.")))?;
        match &model {
            dn_core::model::ModelRef::Byok { provider_id, .. }
                if crate::models::provider(provider_id).is_some() => {}
            _ => {
                return Err(IpcError::invalid(
                    "Only a provider's model can be turned off.",
                ));
            }
        }
        refs.push(model.to_string());
    }
    blocking(&state, move |s| {
        let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
        switch_models(s, &refs, on)
    })
    .await
}

/// [`set_models_on`] after its refs are checked: only a model its provider lists now, or one
/// already off, can be switched (#1964).
fn switch_models(s: &AppState, refs: &[&str], on: bool) -> IpcResult<()> {
    let mut settings = s.settings()?;
    for r in refs {
        let known = r
            .strip_prefix("byok:")
            .and_then(|x| x.split_once(':'))
            .is_some_and(|(p, m)| {
                settings
                    .provider_models
                    .get(p)
                    .is_some_and(|l| l.iter().any(|x| x == m))
            });
        if !known && !settings.models_off.contains(*r) {
            return Err(IpcError::invalid(format!(
                "`{r}` isn't in its provider's list of models."
            )));
        }
    }
    for r in refs {
        if on {
            settings.models_off.remove(*r);
        } else {
            settings.models_off.insert(r.to_string());
        }
    }
    s.save_settings(&settings)
}

/// How many chats use each model (model ref → chats), for the models list's "Used in" (#1964).
#[tauri::command]
pub async fn model_uses(
    state: AppStateRef<'_>,
) -> IpcResult<std::collections::BTreeMap<String, u32>> {
    blocking(&state, |s| Ok(dn_store::chat::model_uses(&*s.db()?)?)).await
}

/// Turns a provider model's own web search on or off (#369). Only a provider's model
/// (`byok:`): a local model or a server has no search of its own.
#[tauri::command]
pub async fn set_native_web_search(
    state: AppStateRef<'_>,
    model_ref: String,
    on: bool,
) -> IpcResult<()> {
    let model: dn_core::model::ModelRef = model_ref
        .parse()
        .map_err(|_| IpcError::invalid(format!("`{model_ref}` isn't a model.")))?;
    let dn_core::model::ModelRef::Byok { provider_id, .. } = &model else {
        return Err(IpcError::invalid(
            "Only a provider's model can search the web by itself.",
        ));
    };
    if crate::models::provider(provider_id).is_none() {
        return Err(IpcError::invalid(
            "Only a provider's model can search the web by itself.",
        ));
    }
    blocking(&state, move |s| {
        let mut settings = s.settings()?;
        if on {
            settings.native_web_search.insert(model.to_string());
        } else {
            settings.native_web_search.remove(&model.to_string());
        }
        s.save_settings(&settings)
    })
    .await
}

/// Sets (or with `None` clears) the context size of a model nobody else knows the size of.
#[tauri::command]
pub async fn set_model_context_size(
    state: AppStateRef<'_>,
    model_ref: String,
    tokens: Option<u32>,
) -> IpcResult<ModelContext> {
    let model = remote_ref(&model_ref)?;
    if let Some(n) = tokens
        && !dn_runtime::USER_SIZE.contains(&n)
    {
        return Err(IpcError::invalid(
            "Enter a whole number of tokens, from 1,024 to 10,000,000.",
        ));
    }
    blocking(&state, move |s| {
        // Only for a provider or server that's set up: nothing is stored for one that isn't.
        s.models
            .get(&model, &s.keys)
            .map_err(crate::agent::model_error)?;
        let mut settings = s.settings()?;
        match tokens {
            Some(n) => settings.context_sizes.insert(model.to_string(), n),
            None => settings.context_sizes.remove(&model.to_string()),
        };
        s.save_settings(&settings)?;
        model_context_of(s, &model)
    })
    .await
}

/// #484: searches the service a removed message came from again, from the person's own
/// words around it and its time. Returns the matches; nothing is written.
#[tauri::command]
pub async fn search_removed(
    state: AppStateRef<'_>,
    message_id: dn_core::Id,
) -> IpcResult<crate::removed::Candidates> {
    let st = Arc::clone(state.inner());
    let exec = tools_executor(&st)?;
    crate::removed::search_one(&st, &*exec, message_id).await
}

/// #484: the same for every removed message in a chat or project, up to
/// `removed::MAX_SEARCHES_PER_RUN` searches, grouped by message for review.
#[tauri::command]
pub async fn search_removed_in(
    state: AppStateRef<'_>,
    scope: crate::removed::Scope,
) -> IpcResult<crate::removed::Batch> {
    let st = Arc::clone(state.inner());
    let exec = tools_executor(&st)?;
    crate::removed::search_in(&st, &*exec, scope).await
}

/// #484: puts back the matches the person chose, after the removed message.
#[tauri::command]
pub async fn put_back_removed(
    state: AppStateRef<'_>,
    search_id: dn_core::Id,
    chosen: Vec<usize>,
) -> IpcResult<dn_store::chat::StoredMessage> {
    blocking(&state, move |s| {
        crate::removed::put_back(s, search_id, &chosen)
    })
    .await
}
