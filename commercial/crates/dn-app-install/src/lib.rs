// SPDX-License-Identifier: Elastic-2.0
//! Install as app (ADR-0024 §5, #1684): the records of the apps a person installed from an
//! artifact, the rules for an app's name, and the strict `almend://app/<id>` link that opens
//! one. An app is a pinned version of an artifact.
//!
//! Every entry point that changes something is a paid feature: the app checks the licence
//! before it calls in here (`almend-desktop-node`'s `apps_entitlement`), and a link only ever
//! names an id that was installed.

pub mod link;
pub mod name;
pub mod records;

pub use link::{AppLink, LinkError};
pub use name::{NameError, check_name};
pub use records::{InstalledApp, Records, RecordsError, Tile};
