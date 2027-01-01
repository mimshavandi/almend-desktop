// SPDX-License-Identifier: Elastic-2.0
//! The client for the licence service (ADR-0041 §4): trials, purchases, refresh, restore and
//! the subscription page. The Node uses it to refresh its licence; the desktop app's Plan
//! screen uses it for everything else.
//!
//! - One fixed address, `https://licence.almend.ai/v1`. `ALMEND_LICENCE_URL` replaces it for
//!   a licence service running on this machine (`http://127.0.0.1:…`) or another https one.
//! - JSON `POST`s only: no email, code or token ever goes in a URL. No redirects, a 15-second
//!   timeout, at most 256 KB read back.
//! - It is called only when the person asks, or for the Node's refresh in a paid licence's
//!   last 30 days (ADR-0041 §4.4). Nothing else is sent.

use std::time::Duration;

use reqwest::{Client, StatusCode, redirect};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::licence::RefreshAnswer;

/// The licence service.
pub const SERVICE_URL: &str = "https://licence.almend.ai/v1";

/// The environment variable that points at another licence service, for running one locally.
pub const URL_VAR: &str = "ALMEND_LICENCE_URL";

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ANSWER: usize = 256 * 1024;

/// Why a call to the licence service didn't work. Each message is a sentence for the person.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ServiceError {
    /// The service couldn't be reached.
    #[error("Can't reach almend.ai. Check your internet connection, then try again.")]
    Unreachable,
    /// The service refused, with its reason code and words.
    #[error("{message}")]
    Refused {
        code: String,
        message: String,
        tries_left: Option<u32>,
    },
    /// The service had a problem of its own.
    #[error("almend.ai couldn't answer right now (error {0}). Try again later.")]
    Server(u16),
    /// The service answered something that isn't what it should.
    #[error("almend.ai didn't answer as expected ({0}). Nothing changed on this computer.")]
    Unexpected(String),
}

impl ServiceError {
    /// The service's reason code, when it refused.
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Refused { code, .. } => Some(code),
            _ => None,
        }
    }
}

/// A new purchase, waiting for its payment.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Claim {
    pub claim_id: String,
    pub claim_secret: String,
    pub checkout_url: String,
}

/// A licence with the token that fetches its renewals.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Issued {
    pub licence: String,
    pub refresh_token: String,
}

/// Where a purchase stands.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ClaimState {
    Pending,
    Ready {
        licence: String,
        refresh_token: String,
    },
}

// The claim secret and refresh token never show in a log, even through `{:?}`.
impl std::fmt::Debug for Claim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Claim")
            .field("claim_id", &self.claim_id)
            .field("checkout_url", &self.checkout_url)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Issued {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Issued").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ClaimState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pending => "Pending",
            Self::Ready { .. } => "Ready { .. }",
        })
    }
}

/// Why an email code is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodePurpose {
    Trial,
    Restore,
}

/// The licence service at one address.
#[derive(Clone)]
pub struct LicenceService {
    base: String,
    http: Client,
}

fn local_http(url: &str) -> bool {
    use url::{Host, Url};
    let Ok(u) = Url::parse(url) else {
        return false;
    };
    u.scheme() == "http"
        && u.username().is_empty()
        && u.password().is_none()
        && match u.host() {
            Some(Host::Domain(d)) => d == "localhost",
            Some(Host::Ipv4(a)) => a.is_loopback(),
            Some(Host::Ipv6(a)) => a.is_loopback(),
            None => false,
        }
}

fn https(url: &str) -> bool {
    url::Url::parse(url)
        .is_ok_and(|u| u.scheme() == "https" && u.host().is_some() && u.username().is_empty())
}

impl LicenceService {
    /// The service at [`SERVICE_URL`], or at `ALMEND_LICENCE_URL` when it is set.
    pub fn from_env(env: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<Self, String> {
        match env(URL_VAR) {
            Some(url) => Self::new(
                url.to_str()
                    .ok_or_else(|| format!("{URL_VAR} isn't text"))?,
            ),
            None => Self::new(SERVICE_URL),
        }
    }

    /// The service at `base`: https, or plain http on this machine only.
    pub fn new(base: &str) -> Result<Self, String> {
        let base = base.trim_end_matches('/');
        let local = local_http(base);
        if !(https(base) || local) {
            return Err(format!(
                "the licence service's address isn't https or on this machine ({base})"
            ));
        }
        let mut builder = Client::builder();
        if local {
            builder = builder.no_proxy();
        }
        let http = builder
            .redirect(redirect::Policy::none())
            .timeout(TIMEOUT)
            .user_agent("almend")
            .build()
            .map_err(|e| format!("couldn't set up the connection to the licence service: {e}"))?;
        Ok(Self {
            base: base.to_owned(),
            http,
        })
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T, ServiceError> {
        let mut r = self
            .http
            .post(format!("{}{path}", self.base))
            .json(&body)
            .send()
            .await
            .map_err(|_| ServiceError::Unreachable)?;
        let status = r.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = r.chunk().await.map_err(|_| ServiceError::Unreachable)? {
            if bytes.len() + chunk.len() > MAX_ANSWER {
                return Err(ServiceError::Unexpected("the answer is too large".into()));
            }
            bytes.extend_from_slice(&chunk);
        }
        if status.is_success() {
            return serde_json::from_slice(&bytes).map_err(|_| {
                ServiceError::Unexpected("the answer isn't in the expected form".into())
            });
        }
        if status.is_server_error() {
            return Err(ServiceError::Server(status.as_u16()));
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(serde_json::from_slice::<Refusal>(&bytes)
                .unwrap_or_else(|_| Refusal {
                    error: "rate_limited".into(),
                    message: "Too many tries. Wait a few minutes, then try again.".into(),
                    tries_left: None,
                })
                .into());
        }
        match serde_json::from_slice::<Refusal>(&bytes) {
            Ok(refusal) => Err(refusal.into()),
            Err(_) => Err(ServiceError::Unexpected(format!(
                "status {}",
                status.as_u16()
            ))),
        }
    }

    /// Sends an 8-digit code to `email`.
    pub async fn send_code(&self, email: &str, purpose: CodePurpose) -> Result<(), ServiceError> {
        let purpose = match purpose {
            CodePurpose::Trial => "trial",
            CodePurpose::Restore => "restore",
        };
        let _: Value = self
            .post("/code", json!({ "email": email, "purpose": purpose }))
            .await?;
        Ok(())
    }

    /// A 14-day trial licence for `email`, confirmed by `code`.
    pub async fn start_trial(&self, email: &str, code: &str) -> Result<String, ServiceError> {
        #[derive(Deserialize)]
        struct Answer {
            licence: String,
        }
        let a: Answer = self
            .post("/trial", json!({ "email": email, "code": code }))
            .await?;
        Ok(a.licence)
    }

    /// Opens a purchase.
    pub async fn claim(&self) -> Result<Claim, ServiceError> {
        let claim: Claim = self.post("/claim", json!({})).await?;
        if !https(&claim.checkout_url) {
            return Err(ServiceError::Unexpected(
                "the checkout page isn't an https address".into(),
            ));
        }
        Ok(claim)
    }

    /// Where the purchase `claim_id` stands.
    pub async fn claim_status(
        &self,
        claim_id: &str,
        claim_secret: &str,
    ) -> Result<ClaimState, ServiceError> {
        self.post(
            "/claim/status",
            json!({ "claim_id": claim_id, "claim_secret": claim_secret }),
        )
        .await
    }

    /// Tells the service the licence was stored, so it can forget the claim.
    pub async fn claim_done(&self, claim_id: &str, claim_secret: &str) -> Result<(), ServiceError> {
        let _: Value = self
            .post(
                "/claim/done",
                json!({ "claim_id": claim_id, "claim_secret": claim_secret }),
            )
            .await?;
        Ok(())
    }

    /// The newest licence for the subscription, the withdrawal list and the subscription's state.
    pub async fn refresh(&self, refresh_token: &str) -> Result<RefreshAnswer, ServiceError> {
        self.post("/refresh", json!({ "refresh_token": refresh_token }))
            .await
    }

    /// The licences bought with `email`, confirmed by `code`.
    pub async fn restore(&self, email: &str, code: &str) -> Result<Vec<Issued>, ServiceError> {
        #[derive(Deserialize)]
        struct Answer {
            licences: Vec<Issued>,
        }
        let a: Answer = self
            .post("/restore", json!({ "email": email, "code": code }))
            .await?;
        Ok(a.licences)
    }

    /// A short-lived link to the payment provider's page for the subscription.
    pub async fn portal(&self, refresh_token: &str) -> Result<String, ServiceError> {
        #[derive(Deserialize)]
        struct Answer {
            url: String,
        }
        let a: Answer = self
            .post("/portal", json!({ "refresh_token": refresh_token }))
            .await?;
        if !https(&a.url) {
            return Err(ServiceError::Unexpected(
                "the subscription page isn't an https address".into(),
            ));
        }
        Ok(a.url)
    }
}

#[derive(Deserialize)]
struct Refusal {
    error: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    tries_left: Option<u32>,
}

impl From<Refusal> for ServiceError {
    fn from(r: Refusal) -> Self {
        // The service's words are shown as they are, but can't flood the screen or hide text.
        let message: String = crate::licence::printable(&r.message)
            .chars()
            .take(300)
            .collect();
        Self::Refused {
            code: r
                .error
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .take(40)
                .collect(),
            message,
            tries_left: r.tries_left,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_never_show_in_debug() {
        let issued = Issued {
            licence: "l".into(),
            refresh_token: "tok-secret".into(),
        };
        let claim = Claim {
            claim_id: "c".into(),
            claim_secret: "claim-secret".into(),
            checkout_url: "https://almend.ai/buy".into(),
        };
        let ready = ClaimState::Ready {
            licence: "l".into(),
            refresh_token: "tok-secret".into(),
        };
        let shown = format!("{issued:?} {claim:?} {ready:?}");
        assert!(!shown.contains("secret"), "{shown}");
    }

    #[test]
    fn only_https_or_this_machine() {
        assert!(LicenceService::new(SERVICE_URL).is_ok());
        assert!(LicenceService::new("http://127.0.0.1:8788/v1").is_ok());
        assert!(LicenceService::new("http://localhost:8788/v1").is_ok());
        assert!(LicenceService::new("http://licence.almend.ai/v1").is_err());
        assert!(LicenceService::new("http://localhost:80@evil.example/v1").is_err());
        assert!(LicenceService::new("ftp://licence.almend.ai").is_err());
        let none = |_: &str| None;
        assert_eq!(LicenceService::from_env(&none).unwrap().base, SERVICE_URL);
    }

    #[test]
    fn a_refusal_keeps_its_code_and_loses_control_characters() {
        let e: ServiceError = Refusal {
            error: "wrong_code".into(),
            message: "That code doesn't match.\u{1b}[2J".into(),
            tries_left: Some(4),
        }
        .into();
        assert_eq!(e.code(), Some("wrong_code"));
        assert_eq!(e.to_string(), "That code doesn't match.[2J");
    }
}
