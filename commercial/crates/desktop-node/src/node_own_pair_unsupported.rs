// SPDX-License-Identifier: Elastic-2.0
//! Settings › Devices › Pair a device, on the computer that is the Node, where the Node has no
//! control channel: Windows has none yet (#261; see `node_own_pair` for the Unix one). Nothing
//! falls back to anything: every call says so with a typed error, and nothing opens.
//!
//! No computer holds the role on Windows (`node_role::activate` refuses there), so the pairing
//! dispatch in `node_pair` never gets here; this keeps that path total and honest if it does.

use crate::error::{IpcError, IpcResult};
use crate::host::AppState;
use crate::node_pair::PairOffer;
use dn_sync::transport::PairProgress;
use std::sync::Arc;

/// Nothing is open here, ever.
#[derive(Default)]
pub struct Own;

fn unavailable() -> IpcError {
    IpcError::new(
        "node_pair_unavailable",
        "Pairing from this computer isn't available on Windows yet (#261). Nothing was changed.",
    )
}

pub async fn start(_state: &Arc<AppState>) -> IpcResult<PairOffer> {
    Err(unavailable())
}

pub async fn progress(_state: &Arc<AppState>) -> IpcResult<PairProgress> {
    Ok(PairProgress::None)
}

pub async fn answer(
    _state: &Arc<AppState>,
    _accepted: bool,
    _attempt: &str,
    _numbers: &str,
) -> IpcResult<PairProgress> {
    Ok(PairProgress::None)
}

pub async fn cancel(_state: &Arc<AppState>) -> IpcResult<()> {
    Ok(())
}

/// Stops anything open (Delete all, the Node going away): nothing is.
pub async fn close(_state: &AppState) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Starting says plainly that it isn't available, with its typed code; nothing is open.
    #[tokio::test]
    async fn pairing_from_this_computer_says_it_is_not_available() {
        let state = crate::test_host::in_memory();
        let err = start(&state).await.unwrap_err();
        assert_eq!(err.code, "node_pair_unavailable");
        assert!(err.message.contains("Windows"), "{}", err.message);
        assert_eq!(progress(&state).await.unwrap(), PairProgress::None);
        cancel(&state).await.unwrap();
    }
}
