//! The list of models Almend won't run (#1248): signed JSON shipped with the app and updated
//! with it, read only after its signature checks out with the owner's key (the same check as
//! the Connect catalogue's, `dn_tools::catalogue::verify`). A list that doesn't check out
//! blocks nothing and says so; there is no unsigned fallback.

use dn_models::denylist::{Denylist, DenylistError, parse};
use dn_tools::catalogue::{CatalogueError, parse_public_key, verify};

const SHIPPED: &[u8] = include_bytes!("../models/denylist.json");
// Unused in `connect_test_key` builds, which trust only the test key.
#[cfg_attr(connect_test_key, allow(dead_code))]
const SHIPPED_SIG: &str = include_str!("../models/denylist.json.sig");
/// The owner's public key (64 hex digits). Empty until the owner makes one
/// (`scripts/models/denylist.mjs new-key`); `build.rs` refuses anything else.
#[cfg_attr(connect_test_key, allow(dead_code))]
const RELEASE_PUBLIC_KEY: &str = include_str!("../models/denylist.pub");

#[cfg(any(test, connect_test_key))]
const TEST_PUBLIC_KEY: &str = include_str!("../models/test-key.pub");
#[cfg(any(test, connect_test_key))]
const SHIPPED_TEST_SIG: &str = include_str!("../models/denylist.json.test-sig");

/// What this build knows about blocked models.
#[derive(Clone, Debug)]
pub enum Status {
    /// The list checked out.
    Active(Denylist),
    /// The owner has no key yet: nothing is blocked, and the Models page says so.
    NoKey,
    /// The shipped list failed its check or can't be read: nothing is blocked on a guess,
    /// and the Models page says so.
    Invalid(String),
}

impl Status {
    pub fn list(&self) -> Option<&Denylist> {
        match self {
            Self::Active(l) => Some(l),
            _ => None,
        }
    }
}

/// What the Models page shows about the list.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct StatusView {
    /// `active`, `no_key` or `invalid`.
    pub state: &'static str,
    /// The day the list was issued (active only).
    pub issued: Option<String>,
    /// More than 30 days old (active only).
    pub stale: bool,
    /// Why it can't be used (invalid only).
    pub message: Option<String>,
}

impl Status {
    pub fn view(&self, today: &str) -> StatusView {
        match self {
            Self::Active(l) => StatusView {
                state: "active",
                issued: Some(l.issued.clone()),
                stale: l.is_stale(today),
                message: None,
            },
            Self::NoKey => StatusView {
                state: "no_key",
                issued: None,
                stale: false,
                message: None,
            },
            Self::Invalid(m) => StatusView {
                state: "invalid",
                issued: None,
                stale: false,
                message: Some(m.clone()),
            },
        }
    }
}

/// The key this build trusts for the list, and the signature to check with it.
fn trusted() -> Result<Option<([u8; 32], &'static str)>, CatalogueError> {
    #[cfg(connect_test_key)]
    {
        let key = parse_public_key(TEST_PUBLIC_KEY)?
            .ok_or_else(|| CatalogueError::Format("test-key.pub is empty".into()))?;
        Ok(Some((key, SHIPPED_TEST_SIG)))
    }
    #[cfg(not(connect_test_key))]
    {
        Ok(parse_public_key(RELEASE_PUBLIC_KEY)?.map(|k| (k, SHIPPED_SIG)))
    }
}

fn check(bytes: &[u8], trusted: Result<Option<([u8; 32], &str)>, CatalogueError>) -> Status {
    let (key, sig) = match trusted {
        Ok(Some(t)) => t,
        Ok(None) => return Status::NoKey,
        Err(e) => return Status::Invalid(e.to_string()),
    };
    if let Err(e) = verify(bytes, sig, &key) {
        return Status::Invalid(e.to_string());
    }
    match parse(bytes) {
        Ok(l) => Status::Active(l),
        Err(e @ (DenylistError::Format(_) | DenylistError::Invalid(_))) => {
            Status::Invalid(e.to_string())
        }
    }
}

/// The shipped list, checked.
pub fn load() -> Status {
    check(SHIPPED, trusted())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key() -> [u8; 32] {
        parse_public_key(TEST_PUBLIC_KEY).unwrap().unwrap()
    }

    #[test]
    fn the_shipped_list_checks_out_with_the_test_key() {
        // Fails after an edit to denylist.json until `node scripts/models/denylist.mjs sign --test`.
        let s = check(SHIPPED, Ok(Some((test_key(), SHIPPED_TEST_SIG))));
        assert!(matches!(s, Status::Active(_)), "{s:?}");
    }

    #[test]
    fn a_list_changed_after_signing_blocks_nothing_and_says_so() {
        let mut edited = SHIPPED.to_vec();
        edited.extend_from_slice(b" ");
        let s = check(&edited, Ok(Some((test_key(), SHIPPED_TEST_SIG))));
        assert!(
            matches!(s, Status::Invalid(m) if m.contains("signature")),
            "bad signature"
        );
    }

    #[test]
    fn the_view_says_stale_after_thirty_days() {
        let s = check(SHIPPED, Ok(Some((test_key(), SHIPPED_TEST_SIG))));
        assert!(!s.view("2026-12-20").stale);
        let v = s.view("2027-03-01");
        assert!(v.stale && v.state == "active" && v.issued.as_deref() == Some("2026-12-20"));
        assert_eq!(Status::NoKey.view("2027-03-01").state, "no_key");
    }

    #[test]
    fn no_key_yet_is_its_own_state() {
        assert!(matches!(check(SHIPPED, Ok(None)), Status::NoKey));
    }

    #[test]
    fn a_wrong_key_is_refused() {
        let s = check(SHIPPED, Ok(Some(([7; 32], SHIPPED_TEST_SIG))));
        assert!(matches!(s, Status::Invalid(_)));
    }

    #[test]
    fn the_release_key_file_is_empty_or_a_key() {
        assert!(parse_public_key(RELEASE_PUBLIC_KEY).is_ok());
        let _ = SHIPPED_SIG;
    }
}
