//! dn-runtime: the agent runtime every surface uses (ADR-0020).
//!
//! - [`assemble`]: the context assembler. Every model call's prompt is put together here, in
//!   the fixed slot order, within the model's real budget (its own tokenizer locally, a
//!   calibrated estimate remotely), with a record of what was left out.
//! - [`policy`]: per-surface policies.
//! - [`estimate`]: token estimates for models that can't count.
//! - [`turn`]: [`TurnBuilder`], dn-agent's per-step hook, so every step of a run is assembled.
//!
//! - [`compact`]: compaction, the running summary of a long conversation.
//!
//! Later stages add memory and retrieval (ADR-0020 rollout); the surfaces move
//! onto it in R1 (chat, `dn chat`, the raw callers).

pub mod assemble;
pub mod compact;
pub mod estimate;
pub mod policy;
pub mod turn;
pub mod user_size;

pub use assemble::{AssembleError, Assembled, Item, Parts, assemble};
pub use compact::{COMPACT_AT, Compaction, Compactor};
pub use estimate::Estimator;
pub use policy::{Overflow, Policy};
pub use turn::{TurnBuilder, estimate_key};
pub use user_size::{USER_SIZE, WithUserSize};

#[cfg(test)]
mod tests;
