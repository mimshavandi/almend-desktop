// SPDX-License-Identifier: Elastic-2.0
//! Add-ons on a Node, managed from a paired desktop (ADR-0013, ADR-0014 §6a): the person's
//! consent for a Node's add-on as a message the desktop signs, the Node's checks of it, and
//! the loader that applies what was allowed. The add-on host's free parts (ownership,
//! consent tables, guards, refusals) are in `dn-addons`.
//!
//! - [`signed_consent`]: the consent as a signed message: the desktop builds and signs it,
//!   the Node checks it.
//! - [`consent`]: the Node keeps what was signed and applies it once.
//! - [`load`]: loads a Node's add-ons with what was allowed.

pub mod consent;
pub mod load;
pub mod signed_consent;
