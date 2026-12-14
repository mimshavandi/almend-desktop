//! dn-relay: the Relay's rules without a network (ADR-0016): signed requests, delivery
//! grants, mailboxes with their limits, and the in-memory rate limits.
//!
//! The HTTP server (`dn relay run`) and the client are separate pieces (#315). This crate
//! holds only ciphertext and per-mailbox limits: it never decrypts, and keeps no network
//! addresses (the rate limiter holds salted hashes in memory only).

#[cfg(feature = "client")]
pub mod client;
pub mod guard;
pub mod limits;
pub mod rate;
pub mod request;
#[cfg(feature = "server")]
pub mod server;
pub mod store;

/// What the Relay refuses, in words a person can read when it reaches the app.
#[derive(Debug, thiserror::Error)]
pub enum RelayError {
    #[error("That request isn't signed correctly.")]
    BadSignature,
    #[error("That request is too old or too new. Check the date and time on this device.")]
    BadTime,
    #[error("That request was already used.")]
    Replay,
    #[error("That mailbox doesn't exist.")]
    NoMailbox,
    #[error("That mailbox exists.")]
    Exists,
    #[error("This mailbox is closed.")]
    Closed,
    #[error("This mailbox is full.")]
    Full,
    #[error("That message is too large.")]
    TooLarge,
    #[error("This mailbox accepts delivery only with a grant from its owner.")]
    NoGrant,
    #[error("That grant isn't valid.")]
    BadGrant,
    #[error("Too many requests. Try again later.")]
    RateLimited,
    #[error("That isn't a valid request: {0}.")]
    Invalid(&'static str),
    #[error("The Relay's storage failed: {0}")]
    Storage(#[from] rusqlite::Error),
}

pub type Result<T> = std::result::Result<T, RelayError>;

/// Schema migrations for this crate (tables prefixed `relay_`).
pub fn migrations() -> &'static [&'static str] {
    &[store::MIGRATION, store::MIGRATION_CAPS]
}

/// The migration set for `dn_store::migrate::run_migrations`.
pub fn migration_set() -> dn_store::migrate::MigrationSet {
    dn_store::migrate::MigrationSet {
        name: "relay",
        migrations: migrations(),
    }
}
