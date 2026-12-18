//! `dn-oml` — Almend as an Open Model Link (OML) host (ADR-0030).
//!
//! OML lets another app, on a phone or a computer, use the models on this computer through a
//! grant the person approved. The specification is the contract
//! (github.com/mimshavandi/open-model-link, v0.1 draft); section references below (OML §n)
//! point to its `spec/` files.
//!
//! This first slice has no network: no iroh, no listener, no pairing. It holds:
//!
//! - [`manifest`]: parsing and checking an app's manifest (OML §3.1, §3.2);
//! - [`matching`]: which of the host's models can serve each capability, with their fit
//!   (OML §3.3, §3.5);
//! - [`store`]: grants, their bound models and activity metadata, in `oml_` tables that
//!   `dn-store` migrates ([`migrations`]);
//! - [`api`]: the transport-agnostic API core: a request and the calling app's endpoint id
//!   in, a response out (OML §4). Endpoints that need inference wait for the inference queue
//!   (ADR-0032) and answer a typed "not implemented yet".
//!
//! **Boundary (ADR-0030 §2).** An app's requests never reach the person's chats, memory,
//! knowledge, tools, connected services or device group. This crate depends on none of
//! them; `tests/boundary.rs` fails if it ever does.

pub mod api;
pub mod error;
mod json;
pub mod manifest;
pub mod matching;
pub mod store;

pub use api::{Host, HostConfig, Outcome, Request, Response};
pub use error::ApiError;
pub use manifest::{ManifestError, ValidManifest, parse_manifest};
pub use matching::{CapabilityMatch, Fit, FitEstimator, HostModel, match_manifest};
pub use store::{EndpointId, Grant, Limits, migrations};
