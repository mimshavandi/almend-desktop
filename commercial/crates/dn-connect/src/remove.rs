// SPDX-License-Identifier: Elastic-2.0
//! `dn-connect-remove v1`: a desktop removes a server from the Node (design note, section
//! 5). `replaces` names the config revision it removes, so a stale message is refused.

use crate::{MAX_MESSAGE, Refusal, check_server_id, envelope};
use dn_sync::devices::DeviceKind;
use dn_sync::identity::{DeviceId, DeviceKeys};
use dn_sync_engine::signed::{self, Ctx, Envelope, Kind};
use serde::Deserialize;
use serde_json::Value;

/// `dn-connect-remove v1`, signed by a desktop.
pub struct ConnectRemove;

impl Kind for ConnectRemove {
    const LABEL: &'static str = "dn-connect-remove";
    const MAX_MESSAGE: usize = MAX_MESSAGE;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop];
    type Payload = Payload;
    fn parse(fields: Value) -> Result<Payload, String> {
        let p: Payload = serde_json::from_value(fields).map_err(|e| e.to_string())?;
        check_server_id(&p.server).map_err(|e| e.to_string())?;
        Ok(p)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    /// The server id to remove.
    pub server: String,
}

/// The signed fields of one message, as a desktop writes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveBody {
    pub node: DeviceId,
    pub signer: DeviceId,
    pub signed_at: i64,
    pub nonce: [u8; 16],
    /// The nonce of the server message the Node holds for this server, as it showed.
    pub replaces: Option<[u8; 16]>,
    pub server: String,
}

impl RemoveBody {
    pub fn to_json(&self) -> Value {
        let mut m = envelope(
            self.node,
            self.signer,
            self.signed_at,
            self.nonce,
            self.replaces,
        );
        m.insert("server".into(), self.server.clone().into());
        Value::Object(m)
    }

    pub fn sign(&self, keys: &DeviceKeys) -> Result<(Vec<u8>, [u8; 64]), String> {
        signed::sign::<ConnectRemove>(keys, &self.to_json())
    }
}

/// The envelope's checks. Whether `replaces` is the revision the Node holds is checked when
/// the removal is applied, in its transaction.
pub fn verify(
    message: &[u8],
    signature: &[u8],
    ctx: &Ctx<'_>,
) -> Result<(Envelope, String), Refusal> {
    let (envelope, p) = signed::verify::<ConnectRemove>(message, signature, ctx)?;
    Ok((envelope, p.server))
}
