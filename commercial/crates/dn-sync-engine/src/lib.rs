// SPDX-License-Identifier: Elastic-2.0
//! The sync engine between a person's devices and their Almend Node (ADR-0014, design note
//! `docs/design/dn-sync.md`), on the shared formats in `dn-sync`:
//!
//! - [`inbox`]: the inbox that applies changes in causal order.
//! - [`group`]: the group key (step 2).
//! - [`records`]: synced records, conflicts and tombstones (step 3).
//! - [`session`]: a sync round between a device and its Node on the direct route (step 4).
//! - [`snapshot`]: snapshots and compaction, so a new device doesn't replay the whole
//!   history (#294).
//! - [`at_rest`]: what the Node keeps sealed at rest.
//! - [`node_call`]: calls a device asks its Node to make.
//! - [`pause`]: pausing a Node's add-ons from a paired device.
//! - [`space`]: shared spaces (ADR-0035): the space chain, its steward, space identities
//!   and the space key.
//!
//! The tables these write are created by `dn_sync::migrations`, so a database keeps one
//! schema whichever build opens it.

pub mod at_rest;
pub mod group;
pub mod inbox;
pub mod node_call;
pub mod node_wire;
pub mod pause;
pub mod records;
pub mod relay_pair;
pub mod session;
pub mod snapshot;
pub mod space;
