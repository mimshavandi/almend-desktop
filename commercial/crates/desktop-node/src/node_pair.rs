// SPDX-License-Identifier: Elastic-2.0
//! Settings › Devices › Pair a device: this computer asks its Node to open a pairing, shows
//! the code (as a QR code and as a link), then the check numbers, and answers them
//! (ADR-0014 §2: "on an already paired device, the user starts pairing", and the device that
//! started it confirms; protocol minor 11).
//!
//! Nothing here keeps the code: it is the Node's, held on the Node for ten minutes. This
//! computer asks, shows what the Node answers, and sends the person's yes or no. Each call
//! is one short connection as a member, as the rest of the Node settings are.

use crate::error::{IpcError, IpcResult};
use crate::host::AppState;
use crate::node::member_channel;
use dn_sync::SyncError;
use dn_sync::transport::PairProgress;
use dn_sync_engine::node_wire;
use dn_sync_engine::node_wire::PairStartOutcome;
use serde::Serialize;
use std::sync::Arc;

/// The code to show.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct PairOffer {
    /// The link: the same thing the QR code holds (the person copies it for a computer).
    pub link: String,
    /// Unix seconds.
    pub expires_at: u64,
    /// The QR code, one string per row, `1` for a dark module.
    pub qr: Vec<String>,
}

/// `Debug` hides the link: it is a live one-time secret, and so is the QR code made from it.
impl std::fmt::Debug for PairOffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairOffer")
            .field("link", &"***")
            .field("expires_at", &self.expires_at)
            .field("qr", &"***")
            .finish()
    }
}

/// The QR code of `text`, as rows of `1` (dark) and `0` (light) modules.
pub(crate) fn qr_rows(text: &str) -> Result<Vec<String>, String> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M)
        .map_err(|e| e.to_string())?;
    let width = code.width();
    let colors = code.to_colors();
    Ok(colors
        .chunks(width)
        .map(|row| {
            row.iter()
                .map(|c| if *c == Color::Dark { '1' } else { '0' })
                .collect()
        })
        .collect())
}

/// What a failure on the open connection says, for this screen.
fn problem(e: SyncError, link: &dn_sync::link::NodeLink) -> IpcError {
    match e {
        SyncError::NodeTooOld { .. } => IpcError::new(
            "node_version",
            "Your Node is too old to pair a device from here. Update it, or run dn node pair \
             on the Node.",
        ),
        e => crate::node::channel_problem(link, &e),
    }
}

/// Asks the Node for a code. `node_pair_busy`, `node_pair_licence`, … carry the sentence to
/// show; `node_pair_unavailable` is a Node that couldn't (its log says why).
pub async fn start(state: &Arc<AppState>) -> IpcResult<PairOffer> {
    if crate::node_role::is_active(state) {
        return crate::node_own_pair::start(state).await;
    }
    let (_, link, mut ch) = member_channel(state).await?;
    let address = link.address.clone();
    let out = node_wire::send_pair_start(&mut ch, address, None)
        .await
        .map_err(|e| problem(e, &link))?;
    let _ = ch.close().await;
    match out {
        PairStartOutcome::Offer { link, expires_at } => {
            let link = link.into_string();
            let qr = qr_rows(&link).map_err(|e| {
                IpcError::new("node_pair_qr", format!("Couldn't draw the code. {e}"))
            })?;
            Ok(PairOffer {
                link,
                expires_at,
                qr,
            })
        }
        PairStartOutcome::Refused { reason, detail } => Err(match reason.as_str() {
            node_wire::PAIR_BUSY => IpcError::new("node_pair_busy", detail.unwrap_or_default()),
            node_wire::PAIR_LICENCE => {
                IpcError::new("node_pair_licence", detail.unwrap_or_default())
            }
            node_wire::PAIR_FULL => IpcError::new("node_pair_full", detail.unwrap_or_default()),
            node_wire::PAIR_KIND => IpcError::new("node_pair_kind", detail.unwrap_or_default()),
            _ => IpcError::new(
                "node_pair_unavailable",
                detail.unwrap_or_else(|| "The Node couldn't open a pairing. Try again.".into()),
            ),
        }),
    }
}

/// Where the pairing stands.
pub async fn progress(state: &Arc<AppState>) -> IpcResult<PairProgress> {
    if crate::node_role::is_active(state) {
        return crate::node_own_pair::progress(state).await;
    }
    let (_, link, mut ch) = member_channel(state).await?;
    let p = node_wire::request_pair_progress(&mut ch)
        .await
        .map_err(|e| problem(e, &link))?;
    let _ = ch.close().await;
    Ok(p)
}

/// "They match" (`true`) or "They don't match" (`false`) for the attempt and numbers the
/// person was shown; the Node ignores an answer for any other.
pub async fn answer(
    state: &Arc<AppState>,
    accepted: bool,
    attempt: &str,
    numbers: &str,
) -> IpcResult<PairProgress> {
    if crate::node_role::is_active(state) {
        return crate::node_own_pair::answer(state, accepted, attempt, numbers).await;
    }
    let (_, link, mut ch) = member_channel(state).await?;
    let p = node_wire::send_pair_answer(&mut ch, accepted, attempt, numbers)
        .await
        .map_err(|e| problem(e, &link))?;
    let _ = ch.close().await;
    Ok(p)
}

/// Closing the dialog: the code stops working.
pub async fn cancel(state: &Arc<AppState>) -> IpcResult<()> {
    if crate::node_role::is_active(state) {
        return crate::node_own_pair::cancel(state).await;
    }
    let (_, link, mut ch) = member_channel(state).await?;
    node_wire::send_pair_cancel(&mut ch)
        .await
        .map_err(|e| problem(e, &link))?;
    let _ = ch.close().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The code a real Node makes (a `PairingLink`'s own text, with its 22-character secret
    /// and the Node's keys) fits a QR code a scanner reads, and the offer's `Debug` hides it.
    #[test]
    fn a_real_pairing_links_qr_code_is_drawn_and_its_offer_hides_the_link() {
        let node = dn_sync::DeviceKeys::generate().unwrap().public();
        let offer = dn_sync_engine::node_pairing::PairingOffer::new(
            "192.168.1.20:7443",
            node,
            1_790_000_000,
        )
        .unwrap();
        let link = offer.link().to_url().to_string();
        assert!(link.starts_with("almend://pair?"), "{link}");
        let rows = qr_rows(&link).unwrap();
        assert!(rows.len() >= 21 && rows.iter().all(|r| r.len() == rows.len()));
        assert!(rows[0].starts_with("1111111") && rows[0].ends_with("1111111"));
        let shown = format!(
            "{:?}",
            PairOffer {
                link: link.clone(),
                expires_at: 5,
                qr: rows,
            }
        );
        assert!(
            !shown.contains("almend://") && !shown.contains("1111111"),
            "{shown}"
        );
        assert!(shown.contains("expires_at: 5"), "{shown}");
    }

    #[test]
    fn the_qr_code_is_a_square_of_modules_that_a_scanner_can_read() {
        let link = "almend://pair?v=2&a=192.168.1.20:7443&m=AAAA&n=BBBB&s=CCCC&e=1790000000";
        let rows = qr_rows(link).unwrap();
        assert!(rows.len() >= 21 && rows.iter().all(|r| r.len() == rows.len()));
        assert!(rows.iter().all(|r| r.chars().all(|c| c == '0' || c == '1')));
        // The three finder squares are in the corners: each starts with seven dark modules.
        assert!(rows[0].starts_with("1111111"));
        assert!(rows[0].ends_with("1111111"));
        assert!(rows[rows.len() - 1].starts_with("1111111"));
        // A different link is a different code.
        assert_ne!(rows, qr_rows(&format!("{link}x")).unwrap());
    }
}
