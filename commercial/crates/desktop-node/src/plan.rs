// SPDX-License-Identifier: Elastic-2.0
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

use crate::error::{IpcError, IpcResult};
use crate::host::AppState;
use dn_node::licence::{RefreshAnswer, Subscription};
use dn_node::licence_service::{ClaimState, CodePurpose, LicenceService, ServiceError};
use dn_secrets::{Secret, SecretId};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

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
        Some("already_paid") => "plan_already_paid",
        Some("other_node") => "plan_other_node",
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
    // Tests can't sign a licence this crate's check accepts; they stand in here.
    #[cfg(test)]
    if let Some(stored) = tests::stored_in_test(&licence) {
        return stored;
    }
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
    match state.secret_store().get(&claim_id()) {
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
        .secret_store()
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
pub async fn plan_view(state: &Arc<AppState>) -> IpcResult<PlanView> {
    let st = state;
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
        .secret_store()
        .get(&claim_id())
        .map_err(|e| IpcError::new("plan", format!("the keychain couldn't be read ({e})")))?
        .is_some();
    let reminders_shown = st.plan_reminders_shown()?;
    Ok(PlanView {
        node,
        subscription,
        from_service,
        waiting_for_payment,
        reminders_shown,
    })
}

/// Sends an 8-digit code to `email` for a trial (`restore` false) or a restore.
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
pub async fn plan_start_trial(
    state: &Arc<AppState>,
    email: String,
    code: String,
) -> IpcResult<PlanView> {
    let licence = service()?
        .start_trial(email.trim(), code.trim())
        .await
        .map_err(service_error)?;
    store_licence(state, licence, None).await?;
    plan_view(state).await
}

/// One purchase step at a time: starting a purchase, checking it and stopping the wait each
/// hold this, so the check that a claim is kept and the making of a new one are one step, and a
/// licence that arrives is stored and confirmed once. The app runs as one instance, so this
/// covers every window (ADR-0041 §4.3, #1981).
static CLAIM_STEP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Starts a purchase: keeps the claim and returns the checkout page to open in the browser.
pub async fn plan_buy(state: &Arc<AppState>) -> IpcResult<String> {
    buy(state, &service()?).await
}

async fn buy(state: &AppState, service: &LicenceService) -> IpcResult<String> {
    let _one = CLAIM_STEP.lock().await;
    // A second claim would replace the first one's secret, and a paid first checkout would
    // then arrive only by Restore.
    if kept_claim(state)?.is_some() {
        return Err(IpcError::new(
            "plan_waiting",
            "A purchase is already waiting. Check it, or stop waiting, before you start another.",
        ));
    }
    let claim = service.claim().await.map_err(service_error)?;
    let kept = serde_json::to_string(&KeptClaim {
        claim_id: claim.claim_id.clone(),
        claim_secret: claim.claim_secret.clone(),
    })
    .map_err(|e| IpcError::new("plan", e.to_string()))?;
    state
        .secret_store()
        .set(&claim_id(), &Secret::new(kept))
        .map_err(|e| IpcError::new("plan", format!("the keychain couldn't be changed ({e})")))?;
    Ok(claim.checkout_url)
}

/// Asks whether the waiting purchase's licence is there. When it is, stores it, confirms
/// with the service and forgets the claim. Returns whether it arrived.
pub async fn plan_check_payment(state: &Arc<AppState>) -> IpcResult<bool> {
    check(state, &service()?).await
}

async fn check(state: &AppState, service: &LicenceService) -> IpcResult<bool> {
    let _one = CLAIM_STEP.lock().await;
    let Some(claim) = kept_claim(state)? else {
        return Ok(false);
    };
    ask(state, service, &claim).await
}

/// Asks the service once about `claim`. A licence that is there is stored, confirmed and the
/// claim forgotten (true). A claim that can never bring a licence is forgotten with the reason.
/// Anything else, the service out of reach included, keeps the claim.
async fn ask(state: &AppState, service: &LicenceService, claim: &KeptClaim) -> IpcResult<bool> {
    match service
        .claim_status(&claim.claim_id, &claim.claim_secret)
        .await
    {
        Ok(ClaimState::Pending) => Ok(false),
        Ok(ClaimState::Ready {
            licence,
            refresh_token,
        }) => {
            store_licence(state, licence, Some(refresh_token)).await?;
            forget_claim(state)?;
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
            forget_claim(state)?;
            Err(IpcError::new(
                "plan_claim_expired",
                "That checkout expired, and nothing was bought with it. Start again with Upgrade to Pro.",
            ))
        }
        // Its payment is being refunded because this Node already has the plan, or the
        // purchase is in use on another Node: this claim brings no licence here. The service's
        // words say what to do.
        Err(e) if matches!(e.code(), Some("already_paid" | "other_node")) => {
            forget_claim(state)?;
            Err(service_error(e))
        }
        Err(e) => Err(service_error(e)),
    }
}

/// Stops waiting for a purchase, after asking the service once whether it was paid: a paid
/// purchase's licence is collected instead (true). An unpaid claim is forgotten (false); the
/// service deletes it after 24 hours. When the service can't be reached the claim is kept and
/// the error says so, so a payment that went through is never followed by a second checkout.
pub async fn plan_cancel_payment(state: &Arc<AppState>) -> IpcResult<bool> {
    stop(state, &service()?).await
}

async fn stop(state: &AppState, service: &LicenceService) -> IpcResult<bool> {
    let _one = CLAIM_STEP.lock().await;
    let kept = state
        .secret_store()
        .get(&claim_id())
        .map_err(|e| IpcError::new("plan", format!("the keychain couldn't be read ({e})")))?;
    let Some(text) = kept else {
        return Ok(false);
    };
    let Ok(claim) = serde_json::from_str::<KeptClaim>(text.expose()) else {
        // A damaged record can't be asked about; removing it is the only way out.
        tracing::warn!("a damaged record of a waiting purchase was removed from the keychain");
        forget_claim(state)?;
        return Ok(false);
    };
    if ask(state, service, &claim).await? {
        return Ok(true);
    }
    forget_claim(state)?;
    Ok(false)
}

/// Enter a licence: checks and stores pasted licence text.
pub async fn plan_enter_licence(state: &Arc<AppState>, licence: String) -> IpcResult<PlanView> {
    store_licence(state, licence, None).await?;
    plan_view(state).await
}

/// Restore a purchase: the emailed code finds the purchases made with `email`, and the one
/// that runs longest is stored.
pub async fn plan_restore(
    state: &Arc<AppState>,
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
        match store_licence(state, issued.licence, Some(issued.refresh_token)).await {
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
pub async fn plan_refresh(state: &Arc<AppState>) -> IpcResult<PlanView> {
    let st = state;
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
pub async fn plan_subscription_page(state: &Arc<AppState>) -> IpcResult<String> {
    let dir = node_dir(state)?;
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
pub async fn plan_reminder_shown(state: &Arc<AppState>, key: String) -> IpcResult<()> {
    let st = state;
    if key.len() > 40 {
        return Err(IpcError::new("plan", "not a reminder"));
    }
    st.add_plan_reminder_shown(key)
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

    use std::sync::atomic::{AtomicUsize, Ordering};

    /// What tests stored as a licence: text starting `test-licence ` stands in for a signed
    /// licence, which this crate's tests can't make.
    static STORED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    pub(super) fn stored_in_test(licence: &str) -> Option<IpcResult<()>> {
        licence.starts_with("test-licence ").then(|| {
            STORED.lock().unwrap().push(licence.to_owned());
            Ok(())
        })
    }

    fn stored(licence: &str) -> usize {
        STORED
            .lock()
            .unwrap()
            .iter()
            .filter(|l| *l == licence)
            .count()
    }
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// What the fake licence service was asked.
    #[derive(Default)]
    struct Asked {
        claims: AtomicUsize,
        done: AtomicUsize,
    }

    /// A licence service on this machine that answers `/claim/status` with `status` (HTTP
    /// status and body), makes claims slowly enough for two to overlap, and counts what it
    /// was asked.
    async fn fake_service(status: (u16, &'static str)) -> (LicenceService, Arc<Asked>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let asked = Arc::new(Asked::default());
        let counts = asked.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let counts = counts.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 4096];
                    // The headers, then as much body as they announce.
                    loop {
                        let n = stream.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        request.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&request).to_string();
                        if let Some(end) = text.find("\r\n\r\n") {
                            let length = text
                                .lines()
                                .find_map(|l| {
                                    l.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                                })
                                .unwrap_or(0);
                            if request.len() >= end + 4 + length {
                                break;
                            }
                        }
                    }
                    let text = String::from_utf8_lossy(&request).to_string();
                    let path = text.split_whitespace().nth(1).unwrap_or("").to_owned();
                    let (code, body) = match path.as_str() {
                        "/v1/claim" => {
                            counts.claims.fetch_add(1, Ordering::SeqCst);
                            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                            (
                                200,
                                r#"{"claim_id":"c1","claim_secret":"s1","checkout_url":"https://almend.ai/buy?claim=c1"}"#,
                            )
                        }
                        "/v1/claim/status" => status,
                        "/v1/claim/done" => {
                            counts.done.fetch_add(1, Ordering::SeqCst);
                            (200, "{}")
                        }
                        _ => (404, "{}"),
                    };
                    let answer = format!(
                        "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(answer.as_bytes()).await;
                });
            }
        });
        (LicenceService::new(&base).unwrap(), asked)
    }

    /// A licence service that isn't there.
    async fn no_service() -> LicenceService {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        drop(listener);
        LicenceService::new(&base).unwrap()
    }

    fn keep(state: &AppState) {
        let kept = r#"{"claim_id":"c0","claim_secret":"s0"}"#;
        state
            .secret_store()
            .set(&claim_id(), &Secret::new(kept.to_owned()))
            .unwrap();
    }

    fn kept(state: &AppState) -> bool {
        state.secret_store().get(&claim_id()).unwrap().is_some()
    }

    /// Two windows pressing Upgrade at once make one claim: the check that one is kept and
    /// the making of a new one are one step.
    #[tokio::test]
    async fn two_buys_at_once_make_one_claim() {
        let st = crate::test_host::in_memory();
        let (service, asked) = fake_service((200, r#"{"state":"pending"}"#)).await;
        let (a, b) = tokio::join!(buy(&st, &service), buy(&st, &service));
        let refused = [&a, &b]
            .iter()
            .filter(|r| matches!(r, Err(e) if e.code == "plan_waiting"))
            .count();
        assert_eq!(refused, 1, "{a:?} {b:?}");
        assert!(a.is_ok() || b.is_ok());
        assert_eq!(asked.claims.load(Ordering::SeqCst), 1);
        assert!(kept(&st));
    }

    /// Stop waiting on a claim that was paid collects its licence instead of forgetting it.
    /// Here the licence can't be stored (this test can't sign one), so the claim stays and
    /// the service isn't told it was collected: a paid claim is never dropped.
    #[tokio::test]
    async fn stop_waiting_on_a_paid_claim_collects_it_and_never_drops_it() {
        let st = crate::test_host::in_memory();
        keep(&st);
        let (service, asked) = fake_service((
            200,
            r#"{"state":"ready","licence":"not a licence","refresh_token":"t"}"#,
        ))
        .await;
        assert!(stop(&st, &service).await.is_err());
        assert!(
            kept(&st),
            "a paid claim is kept until its licence is stored"
        );
        assert_eq!(asked.done.load(Ordering::SeqCst), 0);
        assert_eq!(asked.claims.load(Ordering::SeqCst), 0, "no new claim");
    }

    /// Stop waiting on an unpaid claim forgets it.
    #[tokio::test]
    async fn stop_waiting_on_an_unpaid_claim_forgets_it() {
        let st = crate::test_host::in_memory();
        keep(&st);
        let (service, _) = fake_service((200, r#"{"state":"pending"}"#)).await;
        assert!(!stop(&st, &service).await.unwrap());
        assert!(!kept(&st));
    }

    /// Offline, Stop waiting keeps the claim and says the service couldn't be reached, and a
    /// new purchase stays refused: nothing suggests paying again.
    #[tokio::test]
    async fn offline_the_claim_stays_and_no_checkout_is_offered() {
        let st = crate::test_host::in_memory();
        keep(&st);
        let service = no_service().await;
        let e = stop(&st, &service).await.unwrap_err();
        assert_eq!(e.code, "plan_unreachable");
        assert!(kept(&st));
        assert_eq!(
            check(&st, &service).await.unwrap_err().code,
            "plan_unreachable"
        );
        assert!(kept(&st));
        assert_eq!(buy(&st, &service).await.unwrap_err().code, "plan_waiting");
    }

    /// A claim whose payment is being refunded (the Node already has the plan) or whose
    /// purchase is in use on another Node brings no licence: it is forgotten, with the
    /// service's words.
    #[tokio::test]
    async fn a_claim_that_brings_no_licence_is_forgotten_with_the_reason() {
        for (code, ipc, body) in [
            (
                "already_paid",
                "plan_already_paid",
                r#"{"error":"already_paid","message":"Words from the service."}"#,
            ),
            (
                "other_node",
                "plan_other_node",
                r#"{"error":"other_node","message":"Words from the service."}"#,
            ),
        ] {
            let st = crate::test_host::in_memory();
            keep(&st);
            let (service, _) = fake_service((409, body)).await;
            let e = check(&st, &service).await.unwrap_err();
            assert_eq!(e.code, ipc);
            assert_eq!(e.message, "Words from the service.");
            assert!(!kept(&st), "{code}");
        }
    }

    /// Check now on a paid claim: the licence is stored, then the claim forgotten and the
    /// service told it was collected.
    #[tokio::test]
    async fn check_now_collects_a_paid_licence() {
        let st = crate::test_host::in_memory();
        keep(&st);
        let (service, asked) = fake_service((
            200,
            r#"{"state":"ready","licence":"test-licence check","refresh_token":"t"}"#,
        ))
        .await;
        assert!(check(&st, &service).await.unwrap());
        assert_eq!(stored("test-licence check"), 1);
        assert!(!kept(&st));
        assert_eq!(asked.done.load(Ordering::SeqCst), 1);
    }

    /// Stop waiting on a paid claim collects its licence instead of forgetting the claim.
    #[tokio::test]
    async fn stop_waiting_collects_a_paid_licence() {
        let st = crate::test_host::in_memory();
        keep(&st);
        let (service, asked) = fake_service((
            200,
            r#"{"state":"ready","licence":"test-licence stop","refresh_token":"t"}"#,
        ))
        .await;
        assert!(stop(&st, &service).await.unwrap());
        assert_eq!(stored("test-licence stop"), 1);
        assert!(!kept(&st));
        assert_eq!(asked.done.load(Ordering::SeqCst), 1);
    }

    /// Stopped after the licence was stored and before the claim was forgotten, the next check
    /// collects the same licence again; storing it twice is allowed (`dn_node::licence::add`
    /// refuses only a licence that ends earlier than the one in use).
    #[tokio::test]
    async fn a_licence_collected_twice_is_stored_twice_and_the_claim_goes() {
        let st = crate::test_host::in_memory();
        let (service, _) = fake_service((
            200,
            r#"{"state":"ready","licence":"test-licence twice","refresh_token":"t"}"#,
        ))
        .await;
        keep(&st);
        assert!(check(&st, &service).await.unwrap());
        keep(&st);
        assert!(check(&st, &service).await.unwrap());
        assert_eq!(stored("test-licence twice"), 2);
        assert!(!kept(&st));
    }

    /// Any other answer keeps the claim: a server error, a refusal that isn't one, and an
    /// answer in an unexpected form. Only `unknown_claim`, `already_paid` and `other_node`
    /// forget it.
    #[tokio::test]
    async fn other_answers_keep_the_claim() {
        for answer in [
            (500, "oops"),
            (503, r#"{"error":"unavailable"}"#),
            (404, "not found"),
            (200, "{not json"),
            (200, r#"{"state":"something new"}"#),
        ] {
            let st = crate::test_host::in_memory();
            keep(&st);
            let (service, asked) = fake_service(answer).await;
            assert!(check(&st, &service).await.is_err(), "{answer:?}");
            assert!(kept(&st), "check, {answer:?}");
            assert!(stop(&st, &service).await.is_err(), "{answer:?}");
            assert!(kept(&st), "stop, {answer:?}");
            assert_eq!(asked.done.load(Ordering::SeqCst), 0);
        }
    }

    /// A damaged record can't be asked about: Stop waiting removes it.
    #[tokio::test]
    async fn stop_waiting_removes_a_damaged_record() {
        let st = crate::test_host::in_memory();
        st.secret_store()
            .set(&claim_id(), &Secret::new("not json".to_owned()))
            .unwrap();
        let service = no_service().await;
        assert!(!stop(&st, &service).await.unwrap());
        assert!(!kept(&st));
    }
}
