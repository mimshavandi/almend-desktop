//! This device's long-term identity (ADR-0014 §2): an Ed25519 key pair for signatures and
//! an X25519 key pair for key agreement. Both are created on first start and kept in the
//! device's secret store under `device/identity`. The private keys never leave the device
//! and are never written to SQLite or logs.

use crate::{Result, SyncError, b64};
use aws_lc_rs::agreement::{self, X25519};
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::encoding::{AsBigEndian, Curve25519SeedBin};
use aws_lc_rs::signature::{self, ED25519, Ed25519KeyPair, KeyPair};
use dn_secrets::{Secret, SecretId, SecretStore};
use std::fmt;
use zeroize::Zeroizing;

/// Secret store id of this device's keys.
pub fn secret_id() -> SecretId {
    SecretId::device("identity")
}

/// Format tag of the stored value, so a later format can be told apart.
const STORED_V1: &str = "v1";

/// A device's id: the first 16 bytes of SHA-256 over its two public keys. Shown in logs
/// and device lists; the keys themselves are what authenticate.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(pub [u8; 16]);

impl DeviceId {
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn from_hex(text: &str) -> Option<Self> {
        if text.len() != 32 || !text.is_ascii() {
            return None;
        }
        let mut out = [0u8; 16];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(Self(out))
    }
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({})", self.to_hex())
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// A device's public keys, as other devices know them.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicIdentity {
    pub ed25519: [u8; 32],
    pub x25519: [u8; 32],
}

impl PublicIdentity {
    pub fn id(&self) -> DeviceId {
        let mut both = [0u8; 64];
        both[..32].copy_from_slice(&self.ed25519);
        both[32..].copy_from_slice(&self.x25519);
        let hash = digest(&SHA256, &both);
        let mut id = [0u8; 16];
        id.copy_from_slice(&hash.as_ref()[..16]);
        DeviceId(id)
    }

    /// Checks an Ed25519 signature made by this device.
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<()> {
        signature::UnparsedPublicKey::new(&ED25519, &self.ed25519)
            .verify(message, signature)
            .map_err(|_| SyncError::BadSignature)
    }

    /// Checks an Ed25519 signature under strict verification (ADR-0014 §6a, the rules of
    /// ed25519-dalek's `verify_strict`): neither the key nor the signature's R is a point of
    /// small order, and S is below the group order, so one message has one valid signature
    /// per key. aws-lc-rs refuses S at or above the order itself; the small-order encodings
    /// are checked here, before it.
    pub fn verify_strict(&self, message: &[u8], signature: &[u8]) -> Result<()> {
        if signature.len() != 64
            || is_small_order(&self.ed25519)
            || is_small_order(&signature[..32])
        {
            return Err(SyncError::BadSignature);
        }
        self.verify(message, signature)
    }

    /// The 64 public-key bytes, Ed25519 first.
    pub fn to_bytes(&self) -> [u8; 64] {
        let mut out = [0u8; 64];
        out[..32].copy_from_slice(&self.ed25519);
        out[32..].copy_from_slice(&self.x25519);
        out
    }

    pub fn from_bytes(bytes: &[u8; 64]) -> Self {
        let mut ed25519 = [0u8; 32];
        let mut x25519 = [0u8; 32];
        ed25519.copy_from_slice(&bytes[..32]);
        x25519.copy_from_slice(&bytes[32..]);
        Self { ed25519, x25519 }
    }
}

/// The y-coordinates of Ed25519's eight points of small order (orders 1, 2, 4 and 8), in
/// every 255-bit encoding, canonical or not: 1, p−1, 0, the two order-8 values, and p and
/// p+1 (0 and 1 written at or above p). The list libsodium checks against. The sign bit of x
/// (the top bit of the last byte) is left out, so both signs match.
const SMALL_ORDER_Y: [[u8; 32]; 7] = {
    const fn high(first: u8) -> [u8; 32] {
        let mut out = [0xff; 32];
        out[0] = first;
        out[31] = 0x7f;
        out
    }
    const fn low(first: u8) -> [u8; 32] {
        let mut out = [0; 32];
        out[0] = first;
        out
    }
    [
        // 0: order 4.
        low(0x00),
        // 1: the identity, order 1.
        low(0x01),
        // Order 8.
        [
            0x26, 0xe8, 0x95, 0x8f, 0xc2, 0xb2, 0x27, 0xb0, 0x45, 0xc3, 0xf4, 0x89, 0xf2, 0xef,
            0x98, 0xf0, 0xd5, 0xdf, 0xac, 0x05, 0xd3, 0xc6, 0x33, 0x39, 0xb1, 0x38, 0x02, 0x88,
            0x6d, 0x53, 0xfc, 0x05,
        ],
        // Order 8: p minus the one above.
        [
            0xc7, 0x17, 0x6a, 0x70, 0x3d, 0x4d, 0xd8, 0x4f, 0xba, 0x3c, 0x0b, 0x76, 0x0d, 0x10,
            0x67, 0x0f, 0x2a, 0x20, 0x53, 0xfa, 0x2c, 0x39, 0xcc, 0xc6, 0x4e, 0xc7, 0xfd, 0x77,
            0x92, 0xac, 0x03, 0x7a,
        ],
        // p − 1: order 2.
        high(0xec),
        // p, that is 0: order 4.
        high(0xed),
        // p + 1, that is 1: order 1.
        high(0xee),
    ]
};

/// Whether `point` encodes a point of small order, in any of its encodings.
fn is_small_order(point: &[u8]) -> bool {
    SMALL_ORDER_Y
        .iter()
        .any(|y| point.len() == 32 && point[..31] == y[..31] && point[31] & 0x7f == y[31])
}

impl fmt::Debug for PublicIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicIdentity({})", self.id())
    }
}

/// This device's key pairs. `Debug` prints the device id only.
pub struct DeviceKeys {
    signing: Ed25519KeyPair,
    agreement: agreement::PrivateKey,
    public: PublicIdentity,
}

impl fmt::Debug for DeviceKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceKeys({})", self.public.id())
    }
}

impl DeviceKeys {
    /// Makes new key pairs from the system random number generator.
    pub fn generate() -> Result<Self> {
        let signing =
            Ed25519KeyPair::generate().map_err(|_| SyncError::Crypto("ed25519 keygen"))?;
        let agreement = agreement::PrivateKey::generate(&X25519)
            .map_err(|_| SyncError::Crypto("x25519 keygen"))?;
        Self::assemble(signing, agreement)
    }

    fn assemble(signing: Ed25519KeyPair, agreement: agreement::PrivateKey) -> Result<Self> {
        let ed25519: [u8; 32] = signing
            .public_key()
            .as_ref()
            .try_into()
            .map_err(|_| SyncError::Crypto("ed25519 public key"))?;
        let x_public = agreement
            .compute_public_key()
            .map_err(|_| SyncError::Crypto("x25519 public key"))?;
        let x25519: [u8; 32] = x_public
            .as_ref()
            .try_into()
            .map_err(|_| SyncError::Crypto("x25519 public key"))?;
        Ok(Self {
            signing,
            agreement,
            public: PublicIdentity { ed25519, x25519 },
        })
    }

    pub fn public(&self) -> PublicIdentity {
        self.public
    }

    pub fn id(&self) -> DeviceId {
        self.public.id()
    }

    /// Signs `message` with the device's Ed25519 key.
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        let sig = self.signing.sign(message);
        let mut out = [0u8; 64];
        out.copy_from_slice(sig.as_ref());
        out
    }

    /// The Ed25519 private key as PKCS#8 v1, for rustls's signing key. Zeroized on drop.
    pub(crate) fn signing_pkcs8(&self) -> Result<Zeroizing<Vec<u8>>> {
        let doc = self
            .signing
            .to_pkcs8v1()
            .map_err(|_| SyncError::Crypto("ed25519 pkcs8"))?;
        Ok(Zeroizing::new(doc.as_ref().to_vec()))
    }

    /// The X25519 private key's bytes, for opening HPKE-wrapped group keys. Zeroized on drop.
    pub(crate) fn agreement_secret(&self) -> Result<Zeroizing<[u8; 32]>> {
        let bin: Curve25519SeedBin<'static> = self
            .agreement
            .as_be_bytes()
            .map_err(|_| SyncError::Crypto("x25519 private key"))?;
        let mut out = Zeroizing::new([0u8; 32]);
        out.copy_from_slice(bin.as_ref());
        Ok(out)
    }

    /// The X25519 private key, for key agreement (HPKE comes with sync).
    pub fn agreement_key(&self) -> &agreement::PrivateKey {
        &self.agreement
    }

    /// The stored form: `v1.<ed25519 seed>.<x25519 private key>` in base64url.
    fn to_stored(&self) -> Result<Zeroizing<String>> {
        let seed = self
            .signing
            .seed()
            .map_err(|_| SyncError::Crypto("ed25519 seed"))?;
        let seed: Curve25519SeedBin<'static> = seed
            .as_be_bytes()
            .map_err(|_| SyncError::Crypto("ed25519 seed"))?;
        let x: Curve25519SeedBin<'static> = self
            .agreement
            .as_be_bytes()
            .map_err(|_| SyncError::Crypto("x25519 private key"))?;
        Ok(Zeroizing::new(format!(
            "{STORED_V1}.{}.{}",
            b64::encode(seed.as_ref()),
            b64::encode(x.as_ref())
        )))
    }

    fn from_stored(text: &str) -> Result<Self> {
        let mut parts = text.split('.');
        let (Some(STORED_V1), Some(seed), Some(x), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(SyncError::DamagedKeys("unknown format"));
        };
        let seed = Zeroizing::new(
            b64::decode_array::<32>(seed).ok_or(SyncError::DamagedKeys("signing key"))?,
        );
        let x = Zeroizing::new(
            b64::decode_array::<32>(x).ok_or(SyncError::DamagedKeys("agreement key"))?,
        );
        let signing = Ed25519KeyPair::from_seed_unchecked(seed.as_ref())
            .map_err(|_| SyncError::DamagedKeys("signing key"))?;
        let agreement = agreement::PrivateKey::from_private_key(&X25519, x.as_ref())
            .map_err(|_| SyncError::DamagedKeys("agreement key"))?;
        Self::assemble(signing, agreement)
    }

    /// Loads this device's keys, or creates and saves them on first start.
    ///
    /// A secret store that fails is an error, never a reason to make new keys: new keys
    /// would be a different device, and every pairing would be lost. Stored keys that
    /// can't be read are reported as damaged and left in place.
    pub fn load_or_create(store: &dyn SecretStore) -> Result<Self> {
        Self::load_or_create_at(store, &secret_id())
    }

    /// [`DeviceKeys::load_or_create`] under another secret id: a shared space's identity
    /// (ADR-0035 §4.1) is a key pair of the same shape, kept per space.
    ///
    /// Two first calls in this process can't both create: the check and the save run under
    /// one lock. (The OS keychain has no create-if-absent, so this holds within one process,
    /// which is the only one that opens this store.)
    pub(crate) fn load_or_create_at(store: &dyn SecretStore, id: &SecretId) -> Result<Self> {
        static CREATING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _held = CREATING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(stored) = store.get(id)? {
            return Self::from_stored(stored.expose());
        }
        let keys = Self::generate()?;
        let stored = keys.to_stored()?;
        store.set(id, &Secret::new(stored.as_str()))?;
        Ok(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_secrets::{MemoryStore, SecretError};

    #[test]
    fn keys_are_created_once_and_loaded_after() {
        let store = MemoryStore::new();
        let first = DeviceKeys::load_or_create(&store).unwrap();
        let again = DeviceKeys::load_or_create(&store).unwrap();
        assert_eq!(first.public(), again.public());
        let msg = b"hello";
        again.public().verify(msg, &first.sign(msg)).unwrap();
    }

    #[test]
    fn two_devices_have_different_ids_and_signatures_do_not_cross() {
        let a = DeviceKeys::generate().unwrap();
        let b = DeviceKeys::generate().unwrap();
        assert_ne!(a.id(), b.id());
        let sig = a.sign(b"m");
        assert!(matches!(
            b.public().verify(b"m", &sig),
            Err(SyncError::BadSignature)
        ));
        assert!(matches!(
            a.public().verify(b"other", &sig),
            Err(SyncError::BadSignature)
        ));
    }

    #[test]
    fn damaged_stored_keys_are_reported_and_not_replaced() {
        let store = MemoryStore::with([(secret_id(), Secret::new("v1.not-keys.x"))]);
        assert!(matches!(
            DeviceKeys::load_or_create(&store),
            Err(SyncError::DamagedKeys(_))
        ));
        assert_eq!(
            store.get(&secret_id()).unwrap().unwrap().expose(),
            "v1.not-keys.x"
        );
        let store = MemoryStore::with([(secret_id(), Secret::new("v9.a.b"))]);
        assert!(matches!(
            DeviceKeys::load_or_create(&store),
            Err(SyncError::DamagedKeys("unknown format"))
        ));
    }

    struct Unavailable;
    impl SecretStore for Unavailable {
        fn get(&self, _: &SecretId) -> std::result::Result<Option<Secret>, SecretError> {
            Err(SecretError::Unavailable("no keychain".into()))
        }
        fn set(&self, _: &SecretId, _: &Secret) -> std::result::Result<(), SecretError> {
            panic!("must not write when reading failed")
        }
        fn delete(&self, _: &SecretId) -> std::result::Result<bool, SecretError> {
            Ok(false)
        }
    }

    #[test]
    fn an_unreadable_secret_store_is_an_error_not_a_new_identity() {
        assert!(matches!(
            DeviceKeys::load_or_create(&Unavailable),
            Err(SyncError::Secrets(SecretError::Unavailable(_)))
        ));
    }

    #[test]
    fn device_id_hex_round_trips_and_is_strict() {
        let id = DeviceKeys::generate().unwrap().id();
        assert_eq!(DeviceId::from_hex(&id.to_hex()), Some(id));
        assert_eq!(DeviceId::from_hex("zz"), None);
        assert_eq!(DeviceId::from_hex(&"é".repeat(16)), None);
    }

    /// Strict Ed25519 (ADR-0014 §6a). Each vector is built here from first principles:
    /// aws-lc-rs verifies cofactorless, accepting when `encode(S·B − k·A) == R` with
    /// `k = SHA-512(R ‖ A ‖ M) mod L`. A key made from a seed is `A = a·B`, where `a` is
    /// SHA-512(seed)'s first half, clamped. Scalars mod L are computed below.
    mod strict {
        use super::*;
        use aws_lc_rs::digest::SHA512;

        /// The group order L, little-endian.
        const L: [u8; 32] = [
            0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9,
            0xde, 0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
        ];

        /// A 256-bit number, four little-endian limbs.
        type N = [u64; 4];

        fn n(le: &[u8; 32]) -> N {
            std::array::from_fn(|i| u64::from_le_bytes(le[i * 8..i * 8 + 8].try_into().unwrap()))
        }

        fn bytes(x: N) -> [u8; 32] {
            let mut out = [0; 32];
            for (i, limb) in x.iter().enumerate() {
                out[i * 8..i * 8 + 8].copy_from_slice(&limb.to_le_bytes());
            }
            out
        }

        fn add(a: N, b: N) -> N {
            let mut out = [0; 4];
            let mut carry = 0u128;
            for i in 0..4 {
                let s = a[i] as u128 + b[i] as u128 + carry;
                out[i] = s as u64;
                carry = s >> 64;
            }
            assert_eq!(carry, 0, "no sum here passes 2^256");
            out
        }

        fn ge(a: N, b: N) -> bool {
            a.iter().rev().cmp(b.iter().rev()) != std::cmp::Ordering::Less
        }

        fn sub(a: N, b: N) -> N {
            let mut out = [0; 4];
            let mut borrow = 0i128;
            for i in 0..4 {
                let d = a[i] as i128 - b[i] as i128 - borrow;
                borrow = i128::from(d < 0);
                out[i] = (d + (borrow << 64)) as u64;
            }
            out
        }

        /// `(a + b) mod L`, for `a, b < L`.
        fn add_mod(a: N, b: N) -> N {
            let s = add(a, b);
            if ge(s, n(&L)) { sub(s, n(&L)) } else { s }
        }

        /// A little-endian number of any length, mod L: bit by bit from the top.
        fn reduce(le: &[u8]) -> N {
            let mut r = [0; 4];
            for byte in le.iter().rev() {
                for bit in (0..8).rev() {
                    r = add_mod(r, r);
                    if byte >> bit & 1 == 1 {
                        r = add_mod(r, [1, 0, 0, 0]);
                    }
                }
            }
            r
        }

        /// `(a · b) mod L`, by doubling and adding.
        fn mul_mod(a: N, b: N) -> N {
            let mut r = [0; 4];
            for byte in bytes(b).iter().rev() {
                for bit in (0..8).rev() {
                    r = add_mod(r, r);
                    if byte >> bit & 1 == 1 {
                        r = add_mod(r, a);
                    }
                }
            }
            r
        }

        /// The secret scalar of the key made from `seed`, mod L, and that key.
        fn key_from(seed: [u8; 32]) -> (N, [u8; 32]) {
            let h = aws_lc_rs::digest::digest(&SHA512, &seed);
            let mut a: [u8; 32] = h.as_ref()[..32].try_into().unwrap();
            a[0] &= 248;
            a[31] &= 127;
            a[31] |= 64;
            let pair = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
            (reduce(&a), pair.public_key().as_ref().try_into().unwrap())
        }

        /// `k = SHA-512(R ‖ A ‖ M) mod L`.
        fn challenge(r: &[u8; 32], a: &[u8; 32], m: &[u8]) -> N {
            let mut all = r.to_vec();
            all.extend_from_slice(a);
            all.extend_from_slice(m);
            reduce(aws_lc_rs::digest::digest(&SHA512, &all).as_ref())
        }

        fn sig(r: &[u8; 32], s: N) -> [u8; 64] {
            let mut out = [0; 64];
            out[..32].copy_from_slice(r);
            out[32..].copy_from_slice(&bytes(s));
            out
        }

        fn key(ed25519: [u8; 32]) -> PublicIdentity {
            PublicIdentity {
                ed25519,
                x25519: [9; 32],
            }
        }

        const IDENTITY: [u8; 32] = SMALL_ORDER_Y[1];

        /// A normal signature passes both checks.
        #[test]
        fn a_valid_signature_passes() {
            let keys = DeviceKeys::generate().unwrap();
            let s = keys.sign(b"m");
            keys.public().verify(b"m", &s).unwrap();
            keys.public().verify_strict(b"m", &s).unwrap();
            // Wrong length, or another message: refused.
            assert!(keys.public().verify_strict(b"m", &s[..63]).is_err());
            assert!(keys.public().verify_strict(b"n", &s).is_err());
        }

        /// Malleated: the same signature with S + L. aws-lc-rs refuses S ≥ L itself.
        #[test]
        fn s_plus_the_order_is_refused() {
            let keys = DeviceKeys::generate().unwrap();
            let mut s = keys.sign(b"m");
            let plus = add(n(s[32..].try_into().unwrap()), n(&L));
            s[32..].copy_from_slice(&bytes(plus));
            assert!(
                keys.public().verify(b"m", &s).is_err(),
                "aws-lc-rs refuses it"
            );
            assert!(keys.public().verify_strict(b"m", &s).is_err());
        }

        /// A small-order key, with a large-order R. With A the identity, `S·B − k·A = S·B`;
        /// so R is the key made from a seed (`a·B`) and S its scalar `a`, for any message.
        /// With A of order 8, `k·A` is the identity when `k ≡ 0 (mod 8)`: the message is
        /// searched for until it is (one in eight).
        #[test]
        fn a_small_order_key_is_refused() {
            let (a, r) = key_from([5; 32]);
            for small in [IDENTITY, SMALL_ORDER_Y[2], SMALL_ORDER_Y[3]] {
                let m = (0u32..256)
                    .map(|i| i.to_le_bytes())
                    .find(|m| bytes(challenge(&r, &small, m))[0].is_multiple_of(8))
                    .unwrap();
                let s = sig(&r, a);
                assert!(
                    key(small).verify(&m, &s).is_ok(),
                    "aws-lc-rs accepts a small-order key"
                );
                assert!(key(small).verify_strict(&m, &s).is_err());
            }
        }

        /// A small-order R, with a normal key. R is the identity and `S = k·a`, so
        /// `S·B − k·A = (k·a − k·a)·B`, the identity.
        #[test]
        fn a_small_order_r_is_refused() {
            let (a, pk) = key_from([7; 32]);
            let s = sig(&IDENTITY, mul_mod(challenge(&IDENTITY, &pk, b"m"), a));
            assert!(
                key(pk).verify(b"m", &s).is_ok(),
                "aws-lc-rs accepts a small-order R"
            );
            assert!(key(pk).verify_strict(b"m", &s).is_err());
        }

        /// Both small: A and R the identity and S zero verify for any message.
        #[test]
        fn a_small_order_key_and_r_are_refused() {
            let s = sig(&IDENTITY, [0; 4]);
            for m in [&b"m"[..], b"anything"] {
                assert!(key(IDENTITY).verify(m, &s).is_ok());
                assert!(key(IDENTITY).verify_strict(m, &s).is_err());
            }
        }

        /// Every encoding on the list, either sign, is small; a real key isn't.
        #[test]
        fn the_small_order_list_matches_both_signs_only() {
            for y in SMALL_ORDER_Y {
                let mut neg = y;
                neg[31] |= 0x80;
                assert!(is_small_order(&y) && is_small_order(&neg));
            }
            let real = DeviceKeys::generate().unwrap().public().ed25519;
            assert!(!is_small_order(&real));
            let mut near = IDENTITY;
            near[0] = 2;
            assert!(!is_small_order(&near));
        }
    }

    #[test]
    fn debug_output_never_shows_key_material() {
        let keys = DeviceKeys::generate().unwrap();
        let shown = format!("{keys:?}");
        assert_eq!(shown, format!("DeviceKeys({})", keys.id()));
        let stored = keys.to_stored().unwrap();
        let seed_part = stored.split('.').nth(1).unwrap();
        assert!(!shown.contains(seed_part));
    }
}
