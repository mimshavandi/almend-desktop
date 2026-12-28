//! Commands for Settings › Add-ons and the consent dialog.

use super::{AddonDetail, AddonSummary, ConsentAnswer, ConsentRequest};
use crate::commands::{AppStateRef, blocking};
use crate::error::{IpcError, IpcResult};
use dn_core::Id;
use dn_jobs::JobKey;
use dn_plugin_api::{MissedRunRule, PluginId};

fn bad(message: String) -> IpcError {
    IpcError::invalid(message)
}

fn key(addon: &str, job: &str) -> IpcResult<JobKey> {
    let id = PluginId::new(addon).map_err(|e| bad(e.message))?;
    Ok(JobKey::new(id, job))
}

/// The add-ons of this build. Empty in the regular build: the UI then shows no Add-ons page.
#[tauri::command]
pub async fn addons_list(state: AppStateRef<'_>) -> IpcResult<Vec<AddonSummary>> {
    blocking(&state, |s| s.addons.list(s).map_err(bad)).await
}

#[tauri::command]
pub async fn addon_detail(state: AppStateRef<'_>, id: String) -> IpcResult<AddonDetail> {
    blocking(&state, move |s| s.addons.detail(s, &id).map_err(bad)).await
}

#[tauri::command]
pub async fn addons_pending_consent(state: AppStateRef<'_>) -> IpcResult<Vec<ConsentRequest>> {
    blocking(&state, |s| s.addons.pending_consent(s).map_err(bad)).await
}

/// The consent dialog's answer: `asked` lists the permissions it showed, `answer` which of
/// them the person allowed and the scopes they chose.
#[tauri::command]
pub async fn addon_consent(
    state: AppStateRef<'_>,
    id: String,
    asked: Vec<String>,
    answer: ConsentAnswer,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
        s.addons.consent(s, &id, &asked, answer).map_err(bad)
    })
    .await
}

/// Lets an add-on read a connected service's content, or takes it away (ADR-0022
/// Amendment A). Taking it away removes what the add-on kept from it.
#[tauri::command]
pub async fn addon_set_origin_grant(
    state: AppStateRef<'_>,
    id: String,
    origin: String,
    allowed: bool,
) -> IpcResult<()> {
    let st = std::sync::Arc::clone(state.inner());
    blocking(&state, move |_| {
        st.addons
            .set_origin_grant(&st, &id, &origin, allowed)
            .map_err(bad)
    })
    .await
}

#[tauri::command]
pub async fn addon_set_permission(
    state: AppStateRef<'_>,
    id: String,
    permission: String,
    on: bool,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        s.addons
            .set_permission(s, &id, &permission, on)
            .map_err(bad)
    })
    .await
}

/// Marks an add-on's tool "always ask first", or takes the person's own mark off (#740).
#[tauri::command]
pub async fn addon_set_tool_always_ask(
    state: AppStateRef<'_>,
    id: String,
    tool: String,
    on: bool,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        s.addons.set_tool_always_ask(s, &id, &tool, on).map_err(bad)
    })
    .await
}

#[tauri::command]
pub async fn addon_set_enabled(state: AppStateRef<'_>, id: String, on: bool) -> IpcResult<()> {
    blocking(&state, move |s| {
        s.addons.set_enabled(s, &id, on).map_err(bad)
    })
    .await
}

/// "Local models only" for an add-on's use of the person's models (#272, #349): on by
/// default. `on: false` needs `consent`, from [`addon_cloud_consent_begin`] after the person
/// confirmed "Let ‹add-on› use a cloud model?" (see [`super::Addons::set_models_local_only`]).
#[tauri::command]
pub async fn addon_set_models_local_only(
    state: AppStateRef<'_>,
    id: String,
    on: bool,
    consent: Option<String>,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        s.addons
            .set_models_local_only(s, &id, on, consent.as_deref())
            .map_err(bad)
    })
    .await
}

/// What "Let ‹add-on› use cloud models?" needs to open: a one-time consent for turning an
/// add-on's "Local models only" off, valid for two minutes, and the providers it names.
#[derive(serde::Serialize)]
pub struct CloudConsentBegun {
    pub token: String,
    pub chat_provider: Option<String>,
    pub background_provider: Option<String>,
}

/// Issued when the question opens (from the switch, or from "Review…" on a refused run).
#[tauri::command]
pub async fn addon_cloud_consent_begin(
    state: AppStateRef<'_>,
    id: String,
) -> IpcResult<CloudConsentBegun> {
    blocking(&state, move |s| {
        let shown = super::model::consent_providers(s).map_err(bad)?;
        // What the dialog names is what allowing records, whatever the settings say by then.
        let token = s.addons.begin_cloud_consent(&id, shown.ids).map_err(bad)?;
        Ok(CloudConsentBegun {
            token,
            chat_provider: shown.chat_name,
            background_provider: shown.background_name,
        })
    })
    .await
}

/// Starts add-on background jobs in this computer's time zone (#299). An error when the
/// zone can't be read; then no job runs.
#[tauri::command]
pub async fn addons_start_jobs(state: AppStateRef<'_>) -> IpcResult<()> {
    let s = std::sync::Arc::clone(state.inner());
    s.addons.jobs.start(&s).map_err(bad)
}

#[tauri::command]
pub async fn addons_paused(state: AppStateRef<'_>) -> IpcResult<bool> {
    blocking(&state, |s| s.addons.jobs.paused(s).map_err(bad)).await
}

#[tauri::command]
pub async fn addons_set_paused(state: AppStateRef<'_>, paused: bool) -> IpcResult<()> {
    blocking(&state, move |s| {
        s.addons.jobs.set_paused(s, paused).map_err(bad)
    })
    .await
}

#[tauri::command]
pub async fn addon_set_job_enabled(
    state: AppStateRef<'_>,
    id: String,
    job: String,
    on: bool,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        let k = key(&id, &job)?;
        s.addons.jobs.set_enabled(s, &k, on).map_err(|e| {
            if e == super::jobs::BUDGET_REQUIRED {
                IpcError::new("budget_required", e)
            } else {
                bad(e)
            }
        })
    })
    .await
}

/// The daily token budget for every add-on's background jobs and today's use of it.
#[tauri::command]
pub async fn addons_budget(state: AppStateRef<'_>) -> IpcResult<super::jobs::BudgetView> {
    blocking(&state, |s| s.addons.jobs.budget(s).map_err(bad)).await
}

/// Sets the daily token budget, or removes it with `None`.
#[tauri::command]
pub async fn addons_set_budget(state: AppStateRef<'_>, tokens: Option<u64>) -> IpcResult<()> {
    blocking(&state, move |s| {
        s.addons.jobs.set_budget(s, tokens).map_err(bad)
    })
    .await
}

/// The add-ons the paired Node reports (the "On ‹Node›" card), asked now. Nothing is
/// remembered: a Node that can't be reached shows no list.
#[tauri::command]
pub async fn node_addons(state: AppStateRef<'_>) -> IpcResult<super::node_addons::NodeAddons> {
    let (_, link, mut ch) = crate::node::member_channel(state.inner()).await?;
    let answer = dn_sync::transport::request_addon_list(&mut ch).await;
    let l = match answer {
        Ok(l) => l,
        Err(e) => {
            let _ = ch.close().await;
            return Err(crate::node::channel_problem(&link, &e));
        }
    };
    // The Node's connected services, for the rows that let an add-on read what they return,
    // asked on the same channel. If they can't be read, what add-ons read already is still
    // listed (saving the dialog doesn't drop it unseen), the error is logged and the card says so.
    let listed = dn_sync::transport::request_connect_servers(&mut ch).await;
    let _ = ch.close().await;
    let names = crate::connect::load().ok();
    let mut unavailable = None;
    let ids: Vec<String> = match listed {
        Ok(list) => list.into_iter().map(|s| s.server).collect(),
        Err(e) => {
            eprintln!("almend: couldn't read {}'s Connect services: {e}", l.node);
            unavailable = Some(format!(
                "Couldn't read {}'s services; only the ones in use are listed.",
                l.node
            ));
            l.addons
                .iter()
                .flat_map(|a| a.origins.iter())
                .filter_map(|o| o.strip_prefix("mcp:").map(str::to_owned))
                .collect()
        }
    };
    let servers: Vec<(String, String)> = ids
        .into_iter()
        .map(|id| {
            let service = names
                .as_ref()
                .and_then(|c| c.entries.iter().find(|e| e.id == id))
                .map_or_else(|| id.clone(), |e| e.service.clone());
            (id, service)
        })
        .collect();
    let mut view = super::node_addons::view(&l.node, l.jobs_paused, &l.addons, &servers);
    view.services_unavailable = unavailable;
    Ok(view)
}

/// Pauses or resumes every background job on the Node: signed here, sent once, never queued
/// (ADR-0014 §6a). `Ok` is the state the Node now holds, which the switch shows; an answer
/// that doesn't come is `node_unconfirmed` and the switch stays where the Node last said.
#[tauri::command]
pub async fn node_addons_set_paused(state: AppStateRef<'_>, paused: bool) -> IpcResult<bool> {
    /// How long to wait for the Node's answer once the message has left.
    const ANSWER_SECS: u64 = 30;
    set_node_paused(state.inner(), paused, ANSWER_SECS).await
}

/// Whether the paired Node holds its jobs paused now, as it reports; `None` when it can't be
/// asked in `answer_secs`. Stop everything (#1252) reads it before pausing, so that **Resume
/// jobs** never lifts a pause the person set.
pub(crate) async fn node_jobs_paused(
    state: &std::sync::Arc<crate::state::AppState>,
    answer_secs: u64,
) -> Option<bool> {
    let (_, _, mut ch) = crate::node::member_channel(state).await.ok()?;
    let answer = tokio::time::timeout(
        std::time::Duration::from_secs(answer_secs),
        dn_sync::transport::request_addon_list(&mut ch),
    )
    .await;
    let _ = ch.close().await;
    answer.ok()?.ok().map(|l| l.jobs_paused)
}

/// [`node_addons_set_paused`], waiting `answer_secs` for the Node's answer; Stop everything
/// (#1252) waits less than the add-ons screen does.
pub(crate) async fn set_node_paused(
    state: &std::sync::Arc<crate::state::AppState>,
    paused: bool,
    answer_secs: u64,
) -> IpcResult<bool> {
    use dn_sync::transport;
    let (keys, link, mut ch) = crate::node::member_channel(state).await?;
    let result = async {
        let nonce = dn_sync::change::GroupId::random()
            .map_err(|e| IpcError::new("node", e.to_string()))?
            .0;
        let (message, signature) =
            dn_sync::pause::sign_pause(&keys, link.node.id, paused, dn_store::now_ms(), nonce)
                .map_err(|e| IpcError::new("node", e))?;
        let sent = tokio::time::timeout(
            std::time::Duration::from_secs(answer_secs),
            transport::send_set_paused(&mut ch, &message, &signature),
        )
        .await;
        match sent {
            Ok(Ok(Ok(applied))) => Ok(applied.paused),
            Ok(Ok(Err((reason, _)))) if reason == transport::UNAVAILABLE => Err(IpcError::new(
                "node_unavailable",
                "The Node couldn't check it just now. Nothing changed. Try again.",
            )),
            Ok(Ok(Err((reason, detail)))) => Err(IpcError::new(
                "node_refused",
                detail.unwrap_or_else(|| format!("refused ({reason})")),
            )),
            Ok(Err(dn_sync::SyncError::Refused(reason))) => {
                Err(IpcError::new("node_refused", reason))
            }
            Ok(Err(e @ dn_sync::SyncError::NodeTooOld { .. })) => {
                Err(crate::node::channel_problem(&link, &e))
            }
            Ok(Err(_)) | Err(_) => Err(IpcError::new(
                "node_unconfirmed",
                "The Node hasn't confirmed. It applies the change only if it arrives within 10 minutes.",
            )),
        }
    }
    .await;
    let _ = ch.close().await;
    result
}

/// The person's choice for a Node's add-on: signed here with this computer's key and sent
/// once to the Node, which checks it and answers. What is signed is what the dialog
/// showed (`shown`), never what the Node lists afterwards: an add-on that changed meanwhile
/// is `node_changed`. `node_refused` carries the Node's reason; `node_unavailable` says the
/// Node couldn't check it now; `node_unconfirmed` says the message left and no answer came,
/// so it may still apply.
#[tauri::command]
pub async fn node_addon_consent(
    state: AppStateRef<'_>,
    id: String,
    shown: super::node_addons::Shown,
    answer: ConsentAnswer,
) -> IpcResult<()> {
    use super::node_addons as na;
    use dn_sync::transport::{self, ConsentAnswer as NodeAnswer};
    /// How long to wait for the Node's answer once the message has left.
    const ANSWER_SECS: u64 = 30;
    let (keys, link, mut ch) = crate::node::member_channel(state.inner()).await?;
    let result = async {
        // The Node's own list now: the same add-on as shown, and its last nonce.
        let (node_name, _, addons) = transport::request_addons(&mut ch)
            .await
            .map_err(|e| crate::node::channel_problem(&link, &e))?;
        let addon = addons.iter().find(|a| a.id == id).ok_or_else(|| {
            IpcError::new("node_refused", "The Node doesn't have that add-on any more.")
        })?;
        let db_err = |e: rusqlite::Error| IpcError::new("node", e.to_string());
        // What this computer signed before, if it is what the Node has in force.
        let carried = match &addon.last_nonce {
            Some(n) => na::recorded(&*state.inner().db()?, &id, n)
                .map_err(db_err)?
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let nonce = dn_sync::change::GroupId::random()
            .map_err(|e| IpcError::new("node", e.to_string()))?
            .0;
        let signed_at = dn_store::now_ms();
        let built = na::build_consent(
            link.node.id,
            &keys,
            addon,
            &shown,
            &answer,
            &carried,
            signed_at,
            nonce,
        )
        .map_err(|e| {
            if e == na::CHANGED {
                IpcError::new("node_changed", e)
            } else {
                IpcError::new("node", e)
            }
        })?;
        // Kept before it is sent, so a consent that applies late still carries over.
        na::record(
            &*state.inner().db()?,
            &id,
            &dn_addons::signed_consent::hex(&nonce),
            &built.decisions,
            signed_at,
        )
        .map_err(db_err)?;
        let sent = tokio::time::timeout(
            std::time::Duration::from_secs(ANSWER_SECS),
            transport::send_addon_consent(&mut ch, &built.message, &built.signature),
        )
        .await;
        match sent {
            Ok(Ok(NodeAnswer::Applied(_))) => Ok(()),
            Ok(Ok(NodeAnswer::Refused { reason, .. })) if reason == transport::UNAVAILABLE => {
                Err(IpcError::new(
                    "node_unavailable",
                    "The Node couldn't check it just now. Nothing changed. Try again.",
                ))
            }
            Ok(Ok(NodeAnswer::Refused { reason, detail })) => Err(IpcError::new(
                "node_refused",
                detail.unwrap_or_else(|| format!("refused ({reason})")),
            )),
            Ok(Err(dn_sync::SyncError::Refused(reason))) => {
                Err(IpcError::new("node_refused", reason))
            }
            // The message may have left: no answer isn't a no.
            Ok(Err(_)) | Err(_) => Err(IpcError::new(
                "node_unconfirmed",
                format!(
                    "{node_name} hasn't confirmed. It applies the change only if it arrives within 10 minutes."
                ),
            )),
        }
    }
    .await;
    let _ = ch.close().await;
    result
}

/// The person's missed-run rule; `None` goes back to the add-on's proposal.
#[tauri::command]
pub async fn addon_set_missed_rule(
    state: AppStateRef<'_>,
    id: String,
    job: String,
    rule: Option<MissedRunRule>,
) -> IpcResult<()> {
    blocking(&state, move |s| {
        let k = key(&id, &job)?;
        s.addons.jobs.set_missed_rule(s, &k, rule).map_err(bad)
    })
    .await
}

#[tauri::command]
pub async fn addon_answer_question(
    state: AppStateRef<'_>,
    id: String,
    job: String,
    run_now: bool,
) -> IpcResult<()> {
    let k = key(&id, &job)?;
    let s = std::sync::Arc::clone(state.inner());
    s.addons
        .jobs
        .answer_question(&s, &k, run_now)
        .await
        .map_err(bad)
}

/// "Allow once" or "Dismiss" on a held call, for the arguments the window showed.
#[tauri::command]
pub async fn addon_answer_held(
    state: AppStateRef<'_>,
    held_id: Id,
    approve: bool,
    arguments_sha256: String,
) -> IpcResult<()> {
    let s = std::sync::Arc::clone(state.inner());
    if !approve {
        return blocking(&state, move |s| {
            s.addons.jobs.dismiss_held(s, held_id).map_err(bad)
        })
        .await;
    }
    s.addons
        .jobs
        .answer_held(&s, held_id, true, arguments_sha256)
        .await
        .map_err(bad)
}

/// Calls `on_change` whenever a job ran, a call was held or something was answered, so
/// Settings › Add-ons can reload. A new subscription replaces the old one.
#[tauri::command]
pub async fn addons_watch(
    state: AppStateRef<'_>,
    on_change: tauri::ipc::Channel<()>,
) -> IpcResult<()> {
    state.addons.jobs.on_change(std::sync::Arc::new(move || {
        let _ = on_change.send(());
    }));
    Ok(())
}

/// The add-ons' views, for the sidebar and Settings (ADR-0013 §9.3, #534).
#[tauri::command]
pub async fn addon_views(state: AppStateRef<'_>) -> IpcResult<Vec<super::views::ViewSummary>> {
    Ok(state.addons.views(&state))
}

/// Draws one view: its handler runs at the `read` tier, and the document is checked and
/// filled in with the host's parts before the UI gets it.
#[tauri::command]
pub async fn addon_view_render(
    state: AppStateRef<'_>,
    addon: String,
    view: String,
) -> IpcResult<super::views::RenderedView> {
    let app = std::sync::Arc::clone(&*state);
    app.addons
        .render_view(&app, &addon, &view)
        .await
        .map_err(|m| IpcError::new("unavailable", m))
}

/// A pressed host verb: checked against what the view last drew, and again on its own. The UI
/// opens the screen it names.
#[tauri::command]
pub async fn addon_view_press(
    state: AppStateRef<'_>,
    addon: String,
    view: String,
    verb: dn_plugin_api::HostVerb,
) -> IpcResult<super::views::VerbTarget> {
    state
        .addons
        .press_verb(&state, &addon, &view, &verb)
        .map_err(|m| IpcError::new("not_allowed", m))
}

/// Tells the UI when an add-on asked for one of its views to be drawn again.
#[tauri::command]
pub async fn addon_views_watch(
    state: AppStateRef<'_>,
    on_change: tauri::ipc::Channel<(String, String)>,
) -> IpcResult<()> {
    state
        .addons
        .watch_views(std::sync::Arc::new(move |addon, view| {
            let _ = on_change.send((addon, view));
        }));
    Ok(())
}
