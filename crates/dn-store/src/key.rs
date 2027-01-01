//! The key of an encrypted database: 32 bytes, kept out of logs and wiped when dropped.
//! The same type opens the add-on databases (`dn-addons`) and Almend's own (ADR-0038).

use std::fmt::{self, Write as _};

use zeroize::Zeroizing;

/// A raw 256-bit database key. It is given to SQLCipher as 64 hex digits, so no passphrase
/// stretching is involved: the key is random, not typed.
#[derive(Clone)]
pub struct DbKey(Zeroizing<[u8; 32]>);

impl DbKey {
    /// A key made of exactly these bytes. Make them with a cryptographic random generator.
    pub fn from_bytes(bytes: Zeroizing<[u8; 32]>) -> Self {
        DbKey(bytes)
    }

    /// The 64 hex digits, as the keychain stores them. Hex digits only, so the text can't
    /// break out of a quoted SQL literal.
    pub fn hex(&self) -> Zeroizing<String> {
        let mut s = Zeroizing::new(String::with_capacity(64));
        for b in self.0.iter() {
            // Written in place: no throwaway string holds a digit of the key.
            let _ = write!(s, "{b:02x}");
        }
        s
    }

    /// The key's bytes, for wrapping another key with it. Don't copy them anywhere that isn't
    /// wiped.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Reads the form [`hex`](Self::hex) writes: exactly 64 hex digits, else `None`.
    pub fn from_hex(s: &str) -> Option<DbKey> {
        if s.len() != 64 || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let mut k = Zeroizing::new([0u8; 32]);
        for (i, b) in k.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(DbKey(k))
    }
}

/// Never prints the key.
impl fmt::Debug for DbKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DbKey(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips_and_only_exact_hex_is_read() {
        let key = DbKey::from_bytes(Zeroizing::new([0xAB; 32]));
        let hex = key.hex();
        assert_eq!(hex.as_str(), "ab".repeat(32));
        let back = DbKey::from_hex(hex.as_str()).unwrap();
        assert_eq!(back.hex().as_str(), hex.as_str());
        for bad in [
            "",
            "ab",
            &"ab".repeat(31),
            &"ab".repeat(33),
            &"zz".repeat(32),
            &" b".repeat(32),
        ] {
            assert!(DbKey::from_hex(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn debug_never_shows_the_key() {
        let key = DbKey::from_bytes(Zeroizing::new([0x5A; 32]));
        assert_eq!(format!("{key:?}"), "DbKey(..)");
    }
}
