use super::*;
use std::collections::HashMap;

/// The Keychain, in memory; `broken` makes every read fail.
#[derive(Default)]
struct MemoryKeys {
    items: Mutex<HashMap<String, String>>,
    broken: bool,
}

impl KeyStore for MemoryKeys {
    fn get(&self, name: String) -> Result<Option<String>, MobileError> {
        if self.broken {
            return Err(MobileError::Keychain {
                reason: "locked".into(),
            });
        }
        Ok(self.items.lock().unwrap().get(&name).cloned())
    }
    fn set(&self, name: String, value: String) -> Result<(), MobileError> {
        self.items.lock().unwrap().insert(name, value);
        Ok(())
    }
    fn delete(&self, name: String) -> Result<bool, MobileError> {
        Ok(self.items.lock().unwrap().remove(&name).is_some())
    }
}

fn temp_db(tag: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "dn-mobile-{tag}-{}-{}.db",
        std::process::id(),
        dn_store::now_ms()
    ));
    path.to_string_lossy().into_owned()
}

#[test]
fn keys_are_made_once_and_an_unreadable_keychain_is_an_error() {
    let keys = Arc::new(MemoryKeys::default());
    let a = Phone::open(keys.clone(), temp_db("keys-a")).unwrap();
    let b = Phone::open(keys, temp_db("keys-b")).unwrap();
    assert_eq!(a.device_id(), b.device_id());

    let broken = Arc::new(MemoryKeys {
        broken: true,
        ..Default::default()
    });
    assert!(matches!(
        Phone::open(broken.clone(), temp_db("keys-c")),
        Err(MobileError::Keychain { .. })
    ));
    assert!(broken.items.lock().unwrap().is_empty(), "no new keys made");
}

#[test]
fn links_are_read_without_connecting() {
    let keys = DeviceKeys::generate().unwrap();
    let b64 = dn_sync::b64::encode;
    let link = format!(
        "almend://pair?v=1&a=192.168.1.20:7443&n={}&s={}&e={}",
        b64(&keys.public().to_bytes()),
        b64(&[1; 16]),
        now_secs() + 600
    );
    let preview = read_link(link).unwrap();
    assert_eq!(preview.address.as_deref(), Some("192.168.1.20:7443"));
    assert!(!preview.through_relay);
    assert!(matches!(
        read_link("https://example.com".into()),
        Err(MobileError::Link { .. })
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_only_link_is_refused_with_a_reason() {
    let keys = DeviceKeys::generate().unwrap();
    let b64 = dn_sync::b64::encode;
    let link = format!(
        "almend://pair?v=2&r=https://relay.example.net&m={}&n={}&s={}&e={}",
        b64(&[3; 32]),
        b64(&keys.public().to_bytes()),
        b64(&[1; 16]),
        now_secs() + 600
    );
    let phone = Phone::open(Arc::new(MemoryKeys::default()), temp_db("relay")).unwrap();
    assert!(matches!(
        phone.start_pairing(link.clone(), "x".into()).await,
        Err(MobileError::RelayOnly)
    ));
    assert!(read_link(link).unwrap().through_relay);
}

#[test]
fn the_app_shows_the_cores_words_for_an_error() {
    assert_eq!(
        error_message(MobileError::NotPaired),
        "This phone isn't paired with a Node."
    );
    assert!(error_message(MobileError::RelayOnly).starts_with("This Node can be reached only"));
}
