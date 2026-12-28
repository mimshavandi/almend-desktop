//! dn-addons: the add-on host's parts that don't depend on where it runs (ADR-0013), shared
//! by the desktop app and, next, the Node.
//!
//! - [`consent`]: a Node's add-on consent, signed on a paired desktop (ADR-0014 §6a).
//! - [`signed_consent`]: that consent as a signed message: the desktop builds and signs it,
//!   the Node verifies it, with the same code.
//! - [`db`]: each add-on's own database, encrypted with SQLCipher, with the host's tags on
//!   rows that hold content from a service with its own rules (ADR-0022).
//! - [`load`]: loading a build's add-ons, the same checks on every runtime.
//! - [`model`]: an add-on's model run: the host's header, the output caps, the budget count.
//! - [`store`]: the add-ons' tables (ownership, consent, settings namespaces). The table
//!   names keep their `app_addon_` prefix from when they lived in the app, so existing
//!   databases need no migration.
//! - [`register`] and [`guarded`]: an add-on's `register` and its handlers run with panics
//!   caught.
//! - [`grants_for`]: what an add-on may do, from what the person allowed.
//! - [`NotRunning`] and [`not_offered`]: why an add-on isn't running, and the refusal for a
//!   host service that isn't offered, in the person's words.

pub mod budget;
pub mod consent;
pub mod db;
pub mod load;
pub mod model;
pub mod runtime;
pub mod signed_consent;
pub mod store;
pub mod views;

use dn_plugin_api::{
    Consent, Grants, Permission, Plugin, PluginError, PluginManifest, Registrar, Registrations,
};
use serde::Serialize;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

/// Why an add-on isn't running, in the person's words (AddonsSettings, "Why an add-on
/// isn't running").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NotRunning {
    /// Built for another interface version.
    Incompatible { message: String },
    /// Its manifest or `register` failed, or a claim was refused.
    FailedToStart { message: String },
    /// A handler panicked; off until restart.
    Stopped { message: String },
    /// "Delete all local data" ran; it starts again with the next launch.
    DataDeleted,
}

impl NotRunning {
    pub fn message(&self, name: &str) -> String {
        match self {
            Self::Incompatible { message } => message.clone(),
            Self::FailedToStart { message } => format!("{name} couldn't start: {message}"),
            Self::Stopped { .. } => {
                format!("{name} stopped after an error and is off until Almend restarts.")
            }
            Self::DataDeleted => {
                format!("{name}'s data was deleted. It starts again when Almend restarts.")
            }
        }
    }
}

/// Grants from what was stored, limited to what this version asks for (a permission the
/// add-on no longer asks for is dropped, never carried over); none for an add-on that's
/// turned off.
pub fn grants_for(manifest: &PluginManifest, st: &store::AddonState) -> Grants {
    // An add-on the person turned off may do nothing.
    if !st.enabled {
        return Grants::none();
    }
    let allowed: Vec<Permission> = st
        .allowed
        .iter()
        .copied()
        .filter(|p| manifest.asks_for(*p))
        .collect();
    let consent = Consent::new(allowed)
        .with_chats(st.chats.clone())
        .with_knowledge_projects(st.knowledge.clone());
    Grants::new(manifest, consent).unwrap_or_else(|_| Grants::none())
}

/// Runs `register` with a panic caught: a panicking add-on isn't loaded.
pub fn register(
    plugin: &Arc<dyn Plugin>,
    manifest: &PluginManifest,
) -> Result<Registrations, String> {
    let mut r = Registrar::new(manifest);
    let outcome =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| plugin.register(&mut r)));
    match outcome {
        Ok(Ok(())) => Ok(r.finish()),
        Ok(Err(e)) => Err(e.message),
        Err(_) => Err("it stopped with an internal error while starting".into()),
    }
}

/// Runs `fut`; `None` when it panicked, instead of unwinding into the app.
pub async fn guarded<T>(fut: impl Future<Output = T> + Send) -> Option<T> {
    struct CatchUnwind<F>(Pin<Box<F>>);
    impl<F: Future> Future for CatchUnwind<F> {
        type Output = std::thread::Result<F::Output>;
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            let inner = self.0.as_mut();
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inner.poll(cx))) {
                Ok(Poll::Pending) => Poll::Pending,
                Ok(Poll::Ready(v)) => Poll::Ready(Ok(v)),
                Err(p) => Poll::Ready(Err(p)),
            }
        }
    }
    CatchUnwind(Box::pin(fut)).await.ok()
}

/// A clear message for a host service this version doesn't offer add-ons yet.
pub fn not_offered(caller: &dn_plugin_api::Caller, what: &str) -> PluginError {
    PluginError::unavailable(format!(
        "{} can't use {what}: this version of Almend doesn't offer it to add-ons yet",
        caller.plugin_name
    ))
}
