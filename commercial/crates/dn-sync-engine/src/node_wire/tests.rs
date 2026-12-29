// SPDX-License-Identifier: Elastic-2.0
use super::*;
use crate::node_pairing::accept_speaking;
use dn_sync::DeviceKeys;
use dn_sync::pairing::LinkText;
use tokio::io::{DuplexStream, duplex};

const NOW: u64 = 1_800_000_000;

fn pipe() -> (DuplexStream, DuplexStream) {
    duplex(256 * 1024)
}

/// The pairing link is a live one-time secret: no `{:?}` of a message or an outcome that
/// holds it (a log line, a panic, an error) shows it, and on the wire it is the plain string.
#[test]
fn a_pairing_link_is_hidden_from_debug_and_plain_on_the_wire() {
    let secret = "almend://pair?v=1&a=192.168.1.20:7443&s=SECRETSECRET";
    let message = Message::PairOffer {
        link: LinkText::new(secret),
        expires_at: NOW,
    };
    let outcome = PairStartOutcome::Offer {
        link: LinkText::new(secret),
        expires_at: NOW,
    };
    for shown in [format!("{message:?}"), format!("{outcome:?}")] {
        assert!(
            !shown.contains("SECRETSECRET") && !shown.contains("almend://"),
            "{shown}"
        );
        assert!(shown.contains(&NOW.to_string()), "{shown}");
    }
    let wire = serde_json::to_string(&message).unwrap();
    assert!(wire.contains(&format!("\"link\":\"{secret}\"")), "{wire}");
    assert_eq!(serde_json::from_str::<Message>(&wire).unwrap(), message);
}

/// A Node at minor 1 can't read the add-on messages (it would close the channel), so a
/// device never sends them to it: it stops before sending, saying to update the Node.
#[tokio::test]
async fn a_minor_1_node_is_never_sent_the_add_on_messages() {
    let node = DeviceKeys::generate().unwrap();
    let node_key = node.public().ed25519;
    let laptop = DeviceKeys::generate().unwrap();
    let (a, b) = pipe();
    let old_node = async {
        let mut ch = accept_speaking(b, &node, 1).await.unwrap();
        // What the device sends next, if anything: it closes without a message.
        ch.recv().await
    };
    let device = async {
        let mut ch = connect(a, &laptop, &node_key).await.unwrap();
        assert_eq!(ch.peer_minor(), 1);
        let listed = request_addons(&mut ch).await.unwrap_err();
        let consent = send_addon_consent(&mut ch, b"m", &[0; 64])
            .await
            .unwrap_err();
        ch.close().await.unwrap();
        (listed, consent)
    };
    let (next, (listed, consent)) = tokio::join!(old_node, device);
    for e in [listed, consent] {
        assert!(
            matches!(e, SyncError::NodeTooOld { major: 1, minor: 1 }),
            "{e}"
        );
        assert_eq!(
            e.to_string(),
            "the Node runs an older version (protocol 1.1). Update it to manage its add-ons"
        );
    }
    assert!(next.is_err(), "nothing was sent: {next:?}");
}

/// A Node below minor 9 is never asked for activity (nothing is sent).
#[tokio::test]
async fn a_node_without_the_activity_messages_is_not_asked() {
    let node = DeviceKeys::generate().unwrap();
    let node_key = node.public().ed25519;
    let laptop = DeviceKeys::generate().unwrap();
    let (a, b) = pipe();
    let old_node = async {
        let mut ch = accept_speaking(b, &node, ACTIVITY_MINOR - 1).await.unwrap();
        ch.recv().await
    };
    let device = async {
        let mut ch = connect(a, &laptop, &node_key).await.unwrap();
        let asked = request_activity(&mut ch, 0, 10).await.unwrap_err();
        let dropped = send_activity_drop(&mut ch, 1).await.unwrap_err();
        ch.close().await.unwrap();
        (asked, dropped)
    };
    let (next, (asked, dropped)) = tokio::join!(old_node, device);
    for e in [asked, dropped] {
        assert!(matches!(e, SyncError::NodeTooOld { .. }), "{e}");
    }
    assert!(next.is_err(), "nothing was sent: {next:?}");
}

/// A Node at minor 10 (message versions, no pairing messages) is never asked to open a
/// pairing: minor 11 includes everything at 10, and 10 is turned away with nothing sent.
#[tokio::test]
async fn a_node_without_the_pairing_messages_is_not_asked() {
    const { assert!(PAIR_MINOR > 10 && PROTOCOL_MINOR >= PAIR_MINOR) };
    let node = DeviceKeys::generate().unwrap();
    let node_key = node.public().ed25519;
    let laptop = DeviceKeys::generate().unwrap();
    let (a, b) = pipe();
    let old_node = async {
        let mut ch = accept_speaking(b, &node, PAIR_MINOR - 1).await.unwrap();
        ch.recv().await
    };
    let device = async {
        let mut ch = connect(a, &laptop, &node_key).await.unwrap();
        let started = send_pair_start(&mut ch, Some("192.168.1.20:7443".into()), None)
            .await
            .unwrap_err();
        let looked = request_pair_progress(&mut ch).await.unwrap_err();
        let answered = send_pair_answer(&mut ch, true, "a", "1 2 3")
            .await
            .unwrap_err();
        let cancelled = send_pair_cancel(&mut ch).await.unwrap_err();
        ch.close().await.unwrap();
        [started, looked, answered, cancelled]
    };
    let (next, errors) = tokio::join!(old_node, device);
    for e in errors {
        assert!(matches!(e, SyncError::NodeTooOld { .. }), "{e}");
    }
    assert!(next.is_err(), "nothing was sent: {next:?}");
}

#[test]
fn the_add_on_messages_keep_their_wire_shape() {
    let refused = Message::AddonConsentRefused {
        reason: UNAVAILABLE.into(),
        detail: None,
    };
    let text = serde_json::to_string(&refused).unwrap();
    assert_eq!(
        text,
        r#"{"type":"addon_consent_refused","reason":"unavailable"}"#
    );
    assert_eq!(serde_json::from_str::<Message>(&text).unwrap(), refused);
    assert!(
        ConsentAnswer::Refused {
            reason: UNAVAILABLE.into(),
            detail: None
        }
        .retryable()
    );
    assert!(
        !ConsentAnswer::Refused {
            reason: "clock".into(),
            detail: Some("x".into())
        }
        .retryable()
    );
    assert_eq!(
        serde_json::to_string(&Message::AddonConsent {
            message: "bQ".into(),
            signature: "cw".into()
        })
        .unwrap(),
        r#"{"type":"addon_consent","message":"bQ","signature":"cw"}"#
    );
    assert_eq!(
        serde_json::to_string(&Message::AddonsRequest).unwrap(),
        r#"{"type":"addons_request"}"#
    );
}
