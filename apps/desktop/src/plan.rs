//! Settings › Plan (#1486, design PlanSettings, ADR-0041 §6): the plan's state, and the calls
//! to the licence service (trial, purchase, restore, refresh, the subscription page).
//!
//! **Every licence goes through the Node role.** A trial, a purchase, Enter a licence and
//! Restore all store the licence with [`crate::node_role::activate`] when this computer isn't
//! the Node yet (the first desktop becomes the Node, ADR-0025 §9), or replace it through
//! `dn_node::role::replace_licence`, which refuses a licence that ends earlier than the one in
//! use. Nothing here checks a licence itself: `dn_node` does, the same way the Node does.
//!
//! A purchase's claim (`claim_id` and `claim_secret`) is kept in the keychain until its licence
//! is stored, so quitting during checkout loses nothing (ADR-0041 §4.3).

use crate::commands::AppStateRef;
use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use dn_node::licence::{RefreshAnswer, Subscription};
use dn_node::licence_service::{ClaimState, CodePurpose, LicenceService, ServiceError};
use dn_secrets::{Secret, SecretId};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Where a purchase's claim is kept while it waits for its payment.
pub fn claim_id() -> SecretId {
    SecretId::device("plan.claim")
}

#[derive(Serialize, Deserialize)]
struct KeptClaim {
    claim_id: String,
    claim_secret: String,
}

/// What Settings › Plan shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanView {
    /// The Node role and its licence on this computer.
    pub node: crate::node_role::RoleView,
    /// What the licence service last said about the subscription, if this computer is the
    /// Node and its licence has one.
    pub subscription: Option<Subscription>,
    /// The licence came from the licence service with a refresh token: it can be refreshed
    /// and its subscription page opened.
    pub from_service: bool,
    /// A purchase was started and its licence hasn't arrived yet.
    pub waiting_for_payment: bool,
    /// The end-of-trial reminders already shown (keys from [`reminder_key`]).
    pub reminders_shown: Vec<String>,
}

fn node_dir(state: &AppState) -> IpcResult<PathBuf> {
    state
        .data_dir()
        .map(|d| d.join("node"))
        .ok_or_else(|| IpcError::new("plan", "this app has no data folder to keep a Node in"))
}

fn env(k: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(k)
}

fn now() -> i64 {
    dn_store::now_ms() / 1000
}

fn service() -> IpcResult<LicenceService> {
    LicenceService::from_env(&env).map_err(|e| IpcError::new("plan", e))
}

/// The service's refusal codes reach the screen as the error's code (`plan_<code>`), so it
/// can offer the right next step ("Restore a purchase" after `already_had_trial`).
fn service_error(e: ServiceError) -> IpcError {
    let code: &'static str = match e.code() {
        Some("already_had_trial") => "plan_already_had_trial",
        Some("wrong_code") => "plan_wrong_code",
        Some("code_expired") => "plan_code_expired",
        Some("too_many_tries") => "plan_too_many_tries",
        Some("rate_limited") => "plan_rate_limited",
        Some("invalid_email") => "plan_invalid_email",
        Some("no_purchase") => "plan_no_purchase",
        Some(_) => "plan_refused",
        None if e == ServiceError::Unreachable => "plan_unreachable",
        None => "plan_service",
    };
    IpcError::new(code, e.to_string())
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> IpcResult<T> + Send + 'static,
) -> IpcResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| IpcError::new("plan", e.to_string()))?
}

/// Stores a licence from the service or the person: through the activation when this computer
/// isn't the Node, else as a replacement. Keeps its refresh token when it has one.
async fn store_licence(
    state: &AppState,
    licence: String,
    refresh_token: Option<String>,
) -> IpcResult<()> {
    if !crate::node_role::is_active(state) {
        crate::node_role::activate(state, licence).await?;
        if let Some(token) = refresh_token {
            let dir = node_dir(state)?;
            blocking(move || {
                dn_node::role::keep_refresh_token(&dir, &token, &env)
                    .map_err(|e| IpcError::new("plan", e))
            })
            .await?;
        }
        return Ok(());
    }
    let dir = node_dir(state)?;
    blocking(move || {
        dn_node::role::replace_licence(&dir, &licence, refresh_token.as_deref(), &env, now())
            .map(|_| ())
            .map_err(|e| IpcError::new("node_licence", e))
    })
    .await
}

fn kept_claim(state: &AppState) -> IpcResult<Option<KeptClaim>> {
    match state.keys.store.get(&claim_id()) {
        Ok(None) => Ok(None),
        Ok(Some(text)) => serde_json::from_str(text.expose()).map(Some).map_err(|e| {
            IpcError::new(
                "plan",
                format!("the waiting purchase's record is damaged ({e})"),
            )
        }),
        Err(e) => Err(IpcError::new(
            "plan",
            format!("the keychain couldn't be read ({e})"),
        )),
    }
}

fn forget_claim(state: &AppState) -> IpcResult<()> {
    state
        .keys
        .store
        .delete(&claim_id())
        .map(|_| ())
        .map_err(|e| IpcError::new("plan", format!("the keychain couldn't be changed ({e})")))
}

/// The key a shown end-of-trial reminder is recorded under: the trial's end and which of the
/// two reminders it is, so a later trial would have its own.
pub fn reminder_key(trial_ends_at: i64, after_end: bool) -> String {
    format!(
        "{trial_ends_at}:{}",
        if after_end { "ended" } else { "ending" }
    )
}

/// The plan's state.
#[tauri::command]
pub async fn plan_view(state: AppStateRef<'_>) -> IpcResult<PlanView> {
    let st = state.inner();
    let node = crate::node_role::status(st).await?;
    let (subscription, from_service) = if crate::node_role::is_active(st) {
        let dir = node_dir(st)?;
        blocking(move || {
            let subscription =
                dn_node::role::subscription(&dir, &env).map_err(|e| IpcError::new("plan", e))?;
            let token =
                dn_node::role::refresh_token(&dir, &env).map_err(|e| IpcError::new("plan", e))?;
            Ok((subscription, token.is_some()))
        })
        .await?
    } else {
        (None, false)
    };
    // A damaged record still counts as waiting, so Stop waiting can remove it.
    let waiting_for_payment = st
        .keys
        .store
        .get(&claim_id())
        .map_err(|e| IpcError::new("plan", format!("the keychain couldn't be read ({e})")))?
        .is_some();
    let reminders_shown = st.settings()?.plan_reminders_shown.into_iter().collect();
    Ok(PlanView {
        node,
        subscription,
        from_service,
        waiting_for_payment,
        reminders_shown,
    })
}

/// Sends an 8-digit code to `email` for a trial (`restore` false) or a restore.
#[tauri::command]
pub async fn plan_send_code(email: String, restore: bool) -> IpcResult<()> {
    let purpose = if restore {
        CodePurpose::Restore
    } else {
        CodePurpose::Trial
    };
    service()?
        .send_code(email.trim(), purpose)
        .await
        .map_err(service_error)
}

/// Starts the 14-day trial with the emailed code, and stores its licence.
#[tauri::command]
pub async fn plan_start_trial(
    state: AppStateRef<'_>,
    email: String,
    code: String,
) -> IpcResult<PlanView> {
    let licence = service()?
        .start_trial(email.trim(), code.trim())
        .await
        .map_err(service_error)?;
    store_licence(state.inner(), licence, None).await?;
    plan_view(state).await
}

/// Starts a purchase: keeps the claim and returns the checkout page to open in the browser.
#[tauri::command]
pub async fn plan_buy(state: AppStateRef<'_>) -> IpcResult<String> {
    // A second claim would replace the first one's secret, and a paid first checkout would
    // then arrive only by Restore.
    if kept_claim(state.inner())?.is_some() {
        return Err(IpcError::new(
            "plan_waiting",
            "A purchase is already waiting. Check it, or stop waiting, before you start another.",
        ));
    }
    let claim = service()?.claim().await.map_err(service_error)?;
    let kept = serde_json::to_string(&KeptClaim {
        claim_id: claim.claim_id.clone(),
        claim_secret: claim.claim_secret.clone(),
    })
    .map_err(|e| IpcError::new("plan", e.to_string()))?;
    state
        .inner()
        .keys
        .store
        .set(&claim_id(), &Secret::new(kept))
        .map_err(|e| IpcError::new("plan", format!("the keychain couldn't be changed ({e})")))?;
    Ok(claim.checkout_url)
}

/// Asks whether the waiting purchase's licence is there. When it is, stores it, confirms
/// with the service and forgets the claim. Returns whether it arrived.
#[tauri::command]
pub async fn plan_check_payment(state: AppStateRef<'_>) -> IpcResult<bool> {
    // One check at a time, so a licence that arrives is stored and confirmed once.
    static CHECKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = CHECKING.lock().await;
    let st = state.inner();
    let Some(claim) = kept_claim(st)? else {
        return Ok(false);
    };
    let service = service()?;
    match service
        .claim_status(&claim.claim_id, &claim.claim_secret)
        .await
    {
        Ok(ClaimState::Pending) => Ok(false),
        Ok(ClaimState::Ready {
            licence,
            refresh_token,
        }) => {
            store_licence(st, licence, Some(refresh_token)).await?;
            forget_claim(st)?;
            // The licence is stored and the claim forgotten: a failed confirmation only leaves
            // the claim for the service to delete after 7 days.
            if let Err(e) = service
                .claim_done(&claim.claim_id, &claim.claim_secret)
                .await
            {
                tracing::warn!("the licence service wasn't told the purchase arrived: {e}");
            }
            Ok(true)
        }
        Err(e) if e.code() == Some("unknown_claim") => {
            // Unpaid claims are deleted after 24 hours: nothing was bought with it.
            forget_claim(st)?;
            Err(IpcError::new(
                "plan_claim_expired",
                "That checkout expired, and nothing was bought with it. Start again with Get Almend Mesh.",
            ))
        }
        Err(e) => Err(service_error(e)),
    }
}

/// Stops waiting for a purchase. Nothing is charged by this; a payment made later still
/// arrives by email, and Restore finds it.
#[tauri::command]
pub async fn plan_cancel_payment(state: AppStateRef<'_>) -> IpcResult<()> {
    forget_claim(state.inner())
}

/// Enter a licence: checks and stores pasted licence text.
#[tauri::command]
pub async fn plan_enter_licence(state: AppStateRef<'_>, licence: String) -> IpcResult<PlanView> {
    store_licence(state.inner(), licence, None).await?;
    plan_view(state).await
}

/// Restore a purchase: the emailed code finds the purchases made with `email`, and the one
/// that runs longest is stored.
#[tauri::command]
pub async fn plan_restore(
    state: AppStateRef<'_>,
    email: String,
    code: String,
) -> IpcResult<PlanView> {
    let mut found = service()?
        .restore(email.trim(), code.trim())
        .await
        .map_err(service_error)?;
    // The service lists one licence per active subscription. The longest is tried first;
    // one that can't be stored doesn't hide the others, and if none can, the first refusal
    // is the answer.
    found.sort_by_key(|i| std::cmp::Reverse(licence_end(&i.licence)));
    let mut refused = None;
    for issued in found {
        match store_licence(state.inner(), issued.licence, Some(issued.refresh_token)).await {
            Ok(()) => return plan_view(state).await,
            Err(e) => {
                refused.get_or_insert(e);
            }
        }
    }
    Err(refused.unwrap_or_else(|| {
        IpcError::new("plan_no_purchase", "No purchase was found for that email.")
    }))
}

/// When a licence ends, read without checking it (only to order them; storing checks it).
/// One that can't be read goes last.
fn licence_end(text: &str) -> Option<i64> {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("payload")?.get("expires_at")?.as_i64())
}

/// Check now: fetches the licence's renewal and the subscription's state from the service.
#[tauri::command]
pub async fn plan_refresh(state: AppStateRef<'_>) -> IpcResult<PlanView> {
    let st = state.inner();
    let dir = node_dir(st)?;
    let token = {
        let dir = dir.clone();
        blocking(move || {
            dn_node::role::refresh_token(&dir, &env).map_err(|e| IpcError::new("plan", e))
        })
        .await?
    }
    .ok_or_else(|| {
        IpcError::new(
            "plan",
            "This licence wasn't bought through Almend, so there is nothing to refresh.",
        )
    })?;
    let answer: RefreshAnswer = service()?
        .refresh(token.expose())
        .await
        .map_err(service_error)?;
    blocking(move || {
        dn_node::role::apply_refresh(&dir, &answer, &env, now())
            .map(|_| ())
            .map_err(|e| IpcError::new("node_licence", e))
    })
    .await?;
    plan_view(state).await
}

/// The payment provider's subscription page (cancel, change card, invoices), to open in the
/// browser.
#[tauri::command]
pub async fn plan_subscription_page(state: AppStateRef<'_>) -> IpcResult<String> {
    let dir = node_dir(state.inner())?;
    let token = blocking(move || {
        dn_node::role::refresh_token(&dir, &env).map_err(|e| IpcError::new("plan", e))
    })
    .await?
    .ok_or_else(|| IpcError::new("plan", "This licence has no subscription to manage."))?;
    service()?
        .portal(token.expose())
        .await
        .map_err(service_error)
}

/// Records that an end-of-trial reminder was shown, so it never shows again.
#[tauri::command]
pub async fn plan_reminder_shown(state: AppStateRef<'_>, key: String) -> IpcResult<()> {
    let st = state.inner();
    if key.len() > 40 {
        return Err(IpcError::new("plan", "not a reminder"));
    }
    let mut settings = st.settings()?;
    settings.plan_reminders_shown.insert(key);
    st.save_settings(&settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licences_are_ordered_by_their_end() {
        let a = r#"{"payload":{"expires_at":10}}"#;
        let never = r#"{"payload":{}}"#;
        assert_eq!(licence_end(a), Some(10));
        assert_eq!(licence_end(never), None);
        assert_eq!(licence_end("junk"), None);
        let mut ends = [None, Some(10), Some(30)];
        ends.sort_by_key(|e| std::cmp::Reverse(*e));
        assert_eq!(ends, [Some(30), Some(10), None]);
    }

    #[test]
    fn service_refusals_keep_their_code() {
        let e = service_error(ServiceError::Refused {
            code: "already_had_trial".into(),
            message: "This email has already had a trial.".into(),
            tries_left: None,
        });
        assert_eq!(e.code, "plan_already_had_trial");
        assert_eq!(
            service_error(ServiceError::Unreachable).code,
            "plan_unreachable"
        );
    }

    #[test]
    fn each_trial_has_its_own_reminders() {
        assert_eq!(reminder_key(100, false), "100:ending");
        assert_eq!(reminder_key(100, true), "100:ended");
    }
}
