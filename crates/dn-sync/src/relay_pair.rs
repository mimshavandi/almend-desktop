//! The Relay as pairing uses it (ADR-0014 §4a, ADR-0016 §4.4): the mailbox operations a
//! pairing over the Relay needs. The free Relay client implements them.

use crate::Result;
use crate::identity::DeviceKeys;
use crate::pairing::MailboxId;
use std::future::Future;

/// The Relay as pairing uses it: open mailboxes that take **one** message and then close
/// (ADR-0016 §1, §4.4). `owner` is the mailbox's key pair; the client signs owner requests
/// with it. A real client long-polls in [`fetch`](Self::fetch); `None` means nothing came
/// within its wait.
pub trait PairingRelay {
    /// Creates the open, one-message mailbox of `owner`, deleted at `expires_at` (Unix s).
    fn create(
        &self,
        owner: &DeviceKeys,
        expires_at: u64,
    ) -> impl Future<Output = Result<()>> + Send;
    /// Delivers `sealed` to an open mailbox. Refused once it holds its message or is closed.
    fn deliver(&self, mailbox: MailboxId, sealed: &[u8])
    -> impl Future<Output = Result<()>> + Send;
    /// The mailbox's message, if one came. Doesn't delete it; [`close`](Self::close) does.
    fn fetch(&self, owner: &DeviceKeys) -> impl Future<Output = Result<Option<Vec<u8>>>> + Send;
    /// Closes the mailbox and deletes what it holds.
    fn close(&self, owner: &DeviceKeys) -> impl Future<Output = Result<()>> + Send;
}
