// SPDX-License-Identifier: Elastic-2.0
//! Sealing a message to one device (RFC 9180 HPKE, base mode: X25519, HKDF-SHA256,
//! AES-256-GCM), with the caller's `info` and associated data.
//!
//! Group keys are wrapped to each device with it ([`crate::membership`]); a Connect sign-in's
//! callback is sealed to the Node with it. Each use gives its own `info` label, so a
//! ciphertext made for one can't be opened as the other, and the associated data binds it to
//! what it was made for (a recipient id, a sign-in id).

use dn_sync::identity::{DeviceKeys, PublicIdentity};
use dn_sync::{Result, SyncError};
use hpke::aead::AesGcm256;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, OpModeR, OpModeS, Serializable};
use zeroize::Zeroizing;

type Kem = X25519HkdfSha256;

/// A message sealed to one device: HPKE's encapsulated key and the ciphertext.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sealed {
    pub enc: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

/// Seals `plaintext` to `to`'s X25519 key. `info` names what it is for (a distinct label per
/// use); `aad` is bound to it and must be given again to open it.
pub fn seal_to_device(
    to: &PublicIdentity,
    info: &[u8],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Sealed> {
    let pk = <Kem as hpke::Kem>::PublicKey::from_bytes(&to.x25519)
        .map_err(|_| SyncError::Crypto("hpke public key"))?;
    let (enc, ciphertext) = hpke::single_shot_seal::<AesGcm256, HkdfSha256, Kem>(
        &OpModeS::Base,
        &pk,
        info,
        plaintext,
        aad,
    )
    .map_err(|_| SyncError::Crypto("hpke seal"))?;
    Ok(Sealed {
        enc: enc.to_bytes().to_vec(),
        ciphertext,
    })
}

/// Opens a message sealed to `me` with the same `info` and `aad`. Any other label, other
/// associated data, another recipient or a changed byte is refused.
pub fn open_from(
    me: &DeviceKeys,
    info: &[u8],
    aad: &[u8],
    sealed: &Sealed,
) -> Result<Zeroizing<Vec<u8>>> {
    let secret = me.agreement_secret()?;
    let sk = <Kem as hpke::Kem>::PrivateKey::from_bytes(secret.as_ref())
        .map_err(|_| SyncError::Crypto("hpke private key"))?;
    let enc = <Kem as hpke::Kem>::EncappedKey::from_bytes(&sealed.enc)
        .map_err(|_| SyncError::Protocol("bad sealed message"))?;
    hpke::single_shot_open::<AesGcm256, HkdfSha256, Kem>(
        &OpModeR::Base,
        &sk,
        &enc,
        info,
        &sealed.ciphertext,
        aad,
    )
    .map(Zeroizing::new)
    .map_err(|_| SyncError::Protocol("the sealed message doesn't open"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &[u8] = b"dn-connect-signin v1";

    #[test]
    fn a_message_opens_only_for_its_recipient_label_and_associated_data() {
        let node = DeviceKeys::generate().unwrap();
        let other = DeviceKeys::generate().unwrap();
        let sealed =
            seal_to_device(&node.public(), INFO, b"sign-in 1", b"https://cb?code=x").unwrap();

        let opened = open_from(&node, INFO, b"sign-in 1", &sealed).unwrap();
        assert_eq!(opened.as_slice(), b"https://cb?code=x");

        // Another label (a wrapped group key's), other associated data, another device.
        assert!(open_from(&node, b"dn-sync v1 group key", b"sign-in 1", &sealed).is_err());
        assert!(open_from(&node, INFO, b"sign-in 2", &sealed).is_err());
        assert!(open_from(&other, INFO, b"sign-in 1", &sealed).is_err());

        // A changed byte.
        let mut bad = sealed.clone();
        bad.ciphertext[0] ^= 1;
        assert!(open_from(&node, INFO, b"sign-in 1", &bad).is_err());
    }
}
