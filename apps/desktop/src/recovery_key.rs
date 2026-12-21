//! The recovery key (ADR-0038 §9.1): a second way to the data key, for a computer whose
//! password store has lost Almend's key (a reinstall, a new user account).
//!
//! It is 14 groups of four letters and digits, written down by the person: 13 groups are
//! chosen at random (52 symbols of 5 bits, 260 bits) and the last group is a check, so a
//! mistyped key is told from a wrong one. The alphabet has no look-alikes (no `0 O 1 I`).
//! A wrapping key is derived from the symbols with HKDF-SHA-256 (the secret is random and
//! long, so nothing slower is needed) and wraps the data key beside the password store's
//! wrapping in `almend.keys` (see `data_key`). Almend never keeps the key: it is shown once,
//! and only what it opens is stored.

use crate::commands::{AppStateRef, blocking};
use crate::data_key::Protection;
use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::hkdf::{HKDF_SHA256, KeyType, Salt};
use dn_store::DbKey;
use serde::Serialize;
use zeroize::Zeroizing;

/// 32 symbols, 5 bits each: digits and capital letters without `0 1 I O`.
const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const GROUPS: usize = 14;
const GROUP: usize = 4;
/// The symbols that are the secret; the rest of the key is their check.
const SECRET_SYMBOLS: usize = (GROUPS - 1) * GROUP;

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Not 14 groups of four letters and digits from the alphabet.
    Shape,
    /// The right shape, but the check doesn't match: a typo.
    Check,
}

/// The key, as symbol values (0..32) of the secret part.
pub struct RecoveryKey(Zeroizing<[u8; SECRET_SYMBOLS]>);

struct Len32;
impl KeyType for Len32 {
    fn len(&self) -> usize {
        32
    }
}

impl RecoveryKey {
    pub fn generate() -> Result<Self, &'static str> {
        let mut bytes = Zeroizing::new([0u8; SECRET_SYMBOLS]);
        aws_lc_rs::rand::fill(&mut bytes[..])
            .map_err(|_| "the system couldn't make a random key")?;
        // 32 symbols: the low five bits of a random byte are uniform.
        for b in bytes.iter_mut() {
            *b &= 31;
        }
        Ok(Self(bytes))
    }

    /// The check group: 20 bits of a hash of the secret symbols, as four symbols.
    fn check(&self) -> [u8; GROUP] {
        let mut input = Zeroizing::new(b"almend recovery key check v1".to_vec());
        input.extend_from_slice(&self.0[..]);
        let h = digest(&SHA256, &input);
        let bits = u32::from_be_bytes([0, h.as_ref()[0], h.as_ref()[1], h.as_ref()[2]]) >> 4;
        let mut out = [0u8; GROUP];
        for (i, o) in out.iter_mut().enumerate() {
            *o = ((bits >> (5 * (GROUP - 1 - i))) & 31) as u8;
        }
        out
    }

    /// `K7QM-2XD9-…`: 14 groups joined by `-`.
    pub fn to_text(&self) -> Zeroizing<String> {
        let mut s = Zeroizing::new(String::with_capacity(GROUPS * (GROUP + 1)));
        let check = self.check();
        for (i, v) in self.0.iter().chain(check.iter()).enumerate() {
            if i > 0 && i % GROUP == 0 {
                s.push('-');
            }
            s.push(ALPHABET[usize::from(*v)] as char);
        }
        s
    }

    /// A typed or pasted key: spaces, dashes and case don't matter.
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        let mut symbols = Zeroizing::new(Vec::with_capacity(GROUPS * GROUP));
        for c in text.chars() {
            if c.is_whitespace() || c == '-' {
                continue;
            }
            let c = c.to_ascii_uppercase();
            let v = u8::try_from(c)
                .ok()
                .and_then(|c| ALPHABET.iter().position(|a| *a == c))
                .ok_or(ParseError::Shape)?;
            if symbols.len() == GROUPS * GROUP {
                return Err(ParseError::Shape);
            }
            symbols.push(v as u8);
        }
        if symbols.len() != GROUPS * GROUP {
            return Err(ParseError::Shape);
        }
        let mut secret = Zeroizing::new([0u8; SECRET_SYMBOLS]);
        secret.copy_from_slice(&symbols[..SECRET_SYMBOLS]);
        let key = Self(secret);
        if key.check()[..] != symbols[SECRET_SYMBOLS..] {
            return Err(ParseError::Check);
        }
        Ok(key)
    }

    /// The key that wraps the data key, bound to one database.
    pub fn wrapping_key(&self, database_id: &str) -> DbKey {
        let prk = Salt::new(HKDF_SHA256, database_id.as_bytes()).extract(&self.0[..]);
        let okm = prk
            .expand(&[b"almend recovery wrapping v1"], Len32)
            .expect("32 bytes is within what HKDF-SHA-256 gives");
        let mut out = Zeroizing::new([0u8; 32]);
        okm.fill(&mut out[..])
            .expect("the output is the length asked for");
        DbKey::from_bytes(out)
    }
}

// ---- The commands behind the dialog and the Settings row.

/// What the Settings row says.
#[derive(Debug, Serialize)]
pub struct RecoveryStatus {
    /// The data is encrypted, so there is a key to protect.
    pub available: bool,
    /// When a recovery key was made, in seconds since 1970.
    pub made_at: Option<i64>,
    /// A copy of the data from before encryption is still in the data folder (it goes once a
    /// recovery key is saved, or after seven days).
    pub plain_copy: bool,
}

fn status_of(state: &AppState) -> RecoveryStatus {
    RecoveryStatus {
        available: matches!(state.protection, Protection::Encrypted),
        made_at: state
            .main_db_path()
            .and_then(|db| crate::data_key::recovery_made_at(&db)),
        plain_copy: state
            .main_db_path()
            .is_some_and(|db| crate::data_key::plain_copy_kept(&db)),
    }
}

fn pending(state: &AppState) -> std::sync::MutexGuard<'_, Option<RecoveryKey>> {
    state
        .recovery_pending
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

#[tauri::command]
pub async fn recovery_key_status(state: AppStateRef<'_>) -> IpcResult<RecoveryStatus> {
    Ok(status_of(&state))
}

/// Makes a key for the person to save and returns it, once. It is held (and wiped when it is
/// replaced, confirmed or discarded) but not stored: `recovery_key_confirm` stores what it
/// opens. Making another replaces the held one.
#[tauri::command]
pub async fn recovery_key_make(state: AppStateRef<'_>) -> IpcResult<String> {
    if !status_of(&state).available {
        return Err(IpcError::invalid(
            "Your data isn't encrypted, so there is no key to protect.",
        ));
    }
    let key = RecoveryKey::generate().map_err(|e| IpcError::new("internal", e))?;
    let text = key.to_text().to_string();
    *pending(&state) = Some(key);
    Ok(text)
}

/// "I saved it": the held key becomes the recovery key and an earlier one stops working. If
/// it can't be stored the key stays held, so the person can try again.
#[tauri::command]
pub async fn recovery_key_confirm(state: AppStateRef<'_>) -> IpcResult<RecoveryStatus> {
    blocking(&state, |st| {
        let Some(db) = st.main_db_path() else {
            return Err(IpcError::invalid("There is no database to protect."));
        };
        let held = pending(st);
        let Some(key) = held.as_ref() else {
            return Err(IpcError::invalid("Make a new recovery key first."));
        };
        crate::data_key::add_recovery(&db, st.keys.store.as_ref(), key)
            .map_err(|e| IpcError::new("recovery_key", e.to_string()))?;
        drop(held);
        *pending(st) = None;
        Ok(status_of(st))
    })
    .await
}

/// "Not now", Esc, or a dialog that went away: the held key is forgotten.
#[tauri::command]
pub async fn recovery_key_discard(state: AppStateRef<'_>) -> IpcResult<()> {
    *pending(&state) = None;
    Ok(())
}

/// "Save as a file…": the system's save dialog, then the held key and a line about keeping
/// it. `false` if the person closed the dialog.
#[tauri::command]
pub async fn recovery_key_save(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: AppStateRef<'_>,
) -> IpcResult<bool> {
    use tauri_plugin_dialog::DialogExt;
    let text = pending(&state)
        .as_ref()
        .map(|k| k.to_text())
        .ok_or_else(|| IpcError::invalid("Make a new recovery key first."))?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Save your recovery key")
        .set_file_name("almend-recovery-key.txt")
        .add_filter("Text", &["txt"])
        .set_parent(&window)
        .save_file(move |picked| {
            let _ = tx.send(picked);
        });
    let picked = rx.await.map_err(|_| {
        IpcError::new(
            "internal",
            "The save dialog closed unexpectedly. Try again.",
        )
    })?;
    let Some(path) = picked else {
        return Ok(false);
    };
    let path = path
        .into_path()
        .map_err(|_| IpcError::invalid("That isn't a place on this computer."))?;
    let contents = Zeroizing::new(format!(
        "Almend recovery key\n\n{}\n\nThis opens your Almend data if this computer loses Almend's key. \
         Keep it somewhere safe and away from this computer. Almend doesn't keep it and can't show it again.\n",
        text.as_str()
    ));
    write_private(&path, contents.as_bytes())
        .map_err(|e| IpcError::new("io", format!("Couldn't save the file. {e}")))?;
    Ok(true)
}

/// Writes `bytes` to `path` readable by its owner only (where the system has such a thing),
/// also when the person picked a file that was already there with a wider mode.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    f.write_all(bytes)?;
    f.sync_all()
}

/// "Print…": the system's print dialog for the page, whose print style shows only the key.
#[tauri::command]
pub fn recovery_key_print(window: tauri::WebviewWindow) -> IpcResult<()> {
    window
        .print()
        .map_err(|e| IpcError::new("io", format!("Couldn't open the print dialog. {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_saved_key_file_is_readable_by_its_owner_only_even_over_a_wider_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("almend-rk-{}", dn_core::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let (fresh, wide) = (dir.join("fresh.txt"), dir.join("wide.txt"));
        std::fs::write(&wide, b"old contents that are longer").unwrap();
        std::fs::set_permissions(&wide, std::fs::Permissions::from_mode(0o644)).unwrap();
        for f in [&fresh, &wide] {
            write_private(f, b"KEY").unwrap();
            assert_eq!(std::fs::read(f).unwrap(), b"KEY");
            assert_eq!(
                std::fs::metadata(f).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_key_is_14_groups_of_four_without_look_alikes_and_reads_back() {
        let key = RecoveryKey::generate().unwrap();
        let text = key.to_text();
        let groups: Vec<&str> = text.split('-').collect();
        assert_eq!(groups.len(), 14);
        assert!(groups.iter().all(|g| g.len() == 4));
        assert!(!text.contains(['0', '1', 'I', 'O']));
        let back = RecoveryKey::parse(&text).unwrap();
        assert_eq!(back.0[..], key.0[..]);
        assert_eq!(back.to_text().as_str(), text.as_str());
    }

    #[test]
    fn spaces_dashes_and_case_dont_matter_and_other_shapes_are_refused() {
        let key = RecoveryKey::generate().unwrap();
        let text = key.to_text();
        let loose = format!("  {}  ", text.to_lowercase().replace('-', " "));
        assert!(RecoveryKey::parse(&loose).is_ok());
        let joined: String = text.chars().filter(|c| *c != '-').collect();
        assert!(RecoveryKey::parse(&joined).is_ok());
        for bad in [
            "",
            "ABCD-EFGH",
            &format!("{}-ABCD", text.as_str()),
            &text.replacen(&text[..1], "0", 1),
            &text.replace('-', "_"),
        ] {
            assert_eq!(
                RecoveryKey::parse(bad).err(),
                Some(ParseError::Shape),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_mistyped_key_fails_the_check_and_is_not_taken_for_another_key() {
        // A fixed key, so the check's one chance in a million of missing a typo can't make
        // this test flaky.
        let mut symbols = [0u8; SECRET_SYMBOLS];
        for (i, s) in symbols.iter_mut().enumerate() {
            *s = ((i * 7 + 3) % 32) as u8;
        }
        let key = RecoveryKey(Zeroizing::new(symbols));
        let text = key.to_text().to_string();
        // Every single-symbol change, in every place, is caught.
        for i in (0..text.len()).filter(|i| text.as_bytes()[*i] != b'-') {
            let c = text.as_bytes()[i];
            let other = ALPHABET.iter().find(|a| **a != c).unwrap();
            let mut typo = text.clone().into_bytes();
            typo[i] = *other;
            let typo = String::from_utf8(typo).unwrap();
            assert_eq!(
                RecoveryKey::parse(&typo).err(),
                Some(ParseError::Check),
                "{typo}"
            );
        }
    }

    #[test]
    fn two_keys_differ_and_a_key_wraps_differently_for_each_database() {
        let (a, b) = (
            RecoveryKey::generate().unwrap(),
            RecoveryKey::generate().unwrap(),
        );
        assert_ne!(a.to_text().as_str(), b.to_text().as_str());
        let key = |k: &RecoveryKey, db: &str| k.wrapping_key(db).hex().to_string();
        assert_eq!(key(&a, "db1"), key(&a, "db1"));
        assert_ne!(key(&a, "db1"), key(&a, "db2"));
        assert_ne!(key(&a, "db1"), key(&b, "db1"));
        // The same key typed again derives the same wrapping key.
        let again = RecoveryKey::parse(&a.to_text()).unwrap();
        assert_eq!(key(&a, "db1"), key(&again, "db1"));
    }
}
