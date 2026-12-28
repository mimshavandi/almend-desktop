// SPDX-License-Identifier: Elastic-2.0
//! The Node's stored add-on consents at load (ADR-0014 §6a, "What the Node stores, and how
//! it loads"), said in the Node's log. The consent itself (its kind, signing and checks) is
//! [`dn_addon_consent::signed_consent`], shared with the desktop that signs it.

use dn_addon_consent::load::SignedGrants;
use dn_addon_consent::signed_consent::{VerifyCtx, verify_stored};

/// The grants of each add-on in `addons` whose stored consent holds at this load, said in
/// the log: which have consent, and which rows were refused and why. A row that fails, or
/// can't be read, grants nothing.
pub fn stored_grants(ctx: &VerifyCtx<'_>) -> Vec<SignedGrants> {
    let mut out = Vec::new();
    for a in ctx.addons {
        let row = match dn_addon_consent::consent::signed_consent(ctx.devices, &a.id) {
            Ok(Some(row)) => row,
            Ok(None) => continue,
            Err(e) => {
                eprintln!(
                    "dn node: add-on {} is allowed nothing: its consent can't be read ({e})",
                    a.name
                );
                continue;
            }
        };
        match verify_stored(&row, ctx) {
            Ok(grants) => {
                eprintln!(
                    "dn node: add-on {} has the consent device {} signed at {} (Unix ms)",
                    a.name, row.signer, row.signed_at
                );
                out.push(grants);
            }
            Err(why) => eprintln!(
                "dn node: add-on {} is allowed nothing: its stored consent was refused ({}): {why}",
                a.name,
                why.code()
            ),
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use dn_addon_consent::consent::StoredConsent;
    use dn_addon_consent::signed_consent::test_util::{consent_body, diary, gmail_tools, network};
    use dn_addon_consent::signed_consent::{Refusal, Verified, sign_consent, verify_consent};
    use dn_core::origin::OriginId;
    use dn_plugin_api::PermissionRequest as R;
    use dn_plugin_api::{Permission, PluginId, PluginManifest};
    use dn_store::{Connection, MigrationSet};
    use dn_sync::devices::{DeviceKind, DeviceList};
    use dn_sync::identity::DeviceKeys;

    /// The Node's clock in these tests.
    const NOW: i64 = 1_000_000_000;
    /// When the laptop joined.
    const ADDED: i64 = 1_000;

    struct World {
        conn: Connection,
        node: DeviceKeys,
        laptop: DeviceKeys,
        addons: Vec<PluginManifest>,
    }

    impl World {
        fn new() -> Self {
            let conn = dn_store::open_in_memory(&[
                MigrationSet::new("sync", dn_sync::migrations()),
                MigrationSet::new("app_addons", dn_addons::store::migrations()),
            ])
            .unwrap();
            let node = DeviceKeys::generate().unwrap();
            let laptop = DeviceKeys::generate().unwrap();
            DeviceList::add(&conn, &node.public(), "Node", DeviceKind::Node, None, 0).unwrap();
            DeviceList::add(
                &conn,
                &laptop.public(),
                "Laptop",
                DeviceKind::Desktop,
                None,
                ADDED,
            )
            .unwrap();
            Self {
                conn,
                node,
                laptop,
                addons: vec![diary()],
            }
        }

        fn ctx(&self) -> VerifyCtx<'_> {
            VerifyCtx {
                node: self.node.id(),
                devices: &self.conn,
                now_ms: NOW,
                addons: &self.addons,
            }
        }

        /// The laptop's consent for diary, five seconds old, checked.
        fn check(&self) -> Result<Verified, Refusal> {
            let body = consent_body(
                self.node.id(),
                self.laptop.id(),
                &self.addons[0],
                NOW - 5_000,
            );
            let (m, s) = sign_consent(&self.laptop, &body).unwrap();
            verify_consent(&m, &s, &self.ctx())
        }
    }

    /// The laptop's consent, applied as the Node does, and its stored row.
    fn applied(w: &World) -> StoredConsent {
        let v = w.check().unwrap();
        dn_addon_consent::consent::apply_consent(&w.conn, &v.consent, NOW, |_| true, || {})
            .unwrap();
        dn_addon_consent::consent::signed_consent(&w.conn, &w.addons[0].id)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn a_stored_consent_holds_at_load_without_the_clock_or_the_manifest() {
        let w = World::new();
        let row = applied(&w);
        let at_once = w.check().unwrap().grants;
        // A day later, with no add-on running: the clock and the manifest aren't checked.
        let later = VerifyCtx {
            now_ms: NOW + 86_400_000,
            addons: &[],
            ..w.ctx()
        };
        assert_eq!(verify_stored(&row, &later), Ok(at_once.clone()));
        assert_eq!(stored_grants(&w.ctx()), vec![at_once]);
    }

    #[test]
    fn a_stored_consent_grants_nothing_once_its_signer_is_removed() {
        let w = World::new();
        let row = applied(&w);
        DeviceList::remove(&w.conn, w.laptop.id(), NOW).unwrap();
        assert_eq!(verify_stored(&row, &w.ctx()), Err(Refusal::NotAMember));
        assert!(stored_grants(&w.ctx()).is_empty());
    }

    #[test]
    fn a_stored_consent_signed_before_its_signer_joined_grants_nothing() {
        let w = World::new();
        let row = applied(&w);
        // As if the device list were cleared and the laptop's id paired again later.
        w.conn
            .execute(
                "UPDATE sync_devices SET added_at = ?1 WHERE id = ?2",
                (NOW, w.laptop.id().to_hex()),
            )
            .unwrap();
        assert_eq!(
            verify_stored(&row, &w.ctx()),
            Err(Refusal::BeforePairing {
                signed_at: NOW - 5_000,
                added_at: NOW
            })
        );
        assert!(stored_grants(&w.ctx()).is_empty());
    }

    struct Addon(PluginManifest);

    impl dn_plugin_api::Plugin for Addon {
        fn manifest(&self) -> &PluginManifest {
            &self.0
        }
        fn register(
            &self,
            _: &mut dn_plugin_api::Registrar,
        ) -> Result<(), dn_plugin_api::PluginError> {
            Ok(())
        }
        fn forget_conversation<'a>(
            &'a self,
            _: &'a dn_plugin_api::Host,
            _: dn_core::Id,
        ) -> dn_plugin_api::BoxFuture<'a, Result<(), dn_plugin_api::PluginError>> {
            Box::pin(async { Ok(()) })
        }
        fn delete_all<'a>(
            &'a self,
            _: &'a dn_plugin_api::Host,
        ) -> dn_plugin_api::BoxFuture<'a, Result<(), dn_plugin_api::PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    /// Whether a call needing `p` is refused for the missing permission, asked through a
    /// real `Host`.
    pub(crate) fn denied(
        grants: &dn_plugin_api::GrantsHandle,
        m: &PluginManifest,
        p: Permission,
    ) -> bool {
        use dn_plugin_api::testing::{FakeBackend, block_on};
        let host = dn_plugin_api::Host::new(
            std::sync::Arc::new(FakeBackend::new()),
            grants.clone(),
            dn_plugin_api::Caller::for_job(m, "daily", dn_core::Id::new()),
        );
        let kind = match p {
            Permission::Memory => block_on(host.memory().list()).err().map(|e| e.kind),
            Permission::Network => block_on(
                host.http()
                    .send(dn_plugin_api::HttpRequest::get("https://api.example.com/")),
            )
            .err()
            .map(|e| e.kind),
            other => panic!("no call for {other:?} here"),
        };
        kind == Some(dn_plugin_api::ErrorKind::PermissionDenied)
    }

    /// A new version that changed one request: the stored consent still holds, and `load`
    /// drops only that permission (and keeps the origin of the unchanged tools request).
    #[test]
    fn a_changed_request_drops_only_its_permission_at_load() {
        let w = World::new();
        applied(&w);
        let next = PluginManifest::new(PluginId::new("diary").unwrap(), "Diary", "1.1.0")
            .with_permission(R::Memory)
            .with_permission(network("evil.example.com"))
            .with_permission(gmail_tools())
            .with_permission(R::ChatsRead);
        for (m, network_allowed) in [(w.addons[0].clone(), true), (next, false)] {
            let ctx = VerifyCtx {
                addons: std::slice::from_ref(&m),
                ..w.ctx()
            };
            let grants = stored_grants(&ctx);
            assert_eq!(grants.len(), 1, "the row holds for {}", m.version);
            let loaded = dn_addon_consent::load::load(
                || Some(&w.conn),
                vec![std::sync::Arc::new(Addon(m.clone()))],
                dn_addon_consent::load::Consent::Signed(grants),
            );
            let l = &loaded[0];
            assert!(l.loaded(), "{:?}", l.not_running);
            assert!(!denied(&l.grants, &m, Permission::Memory), "{}", m.version);
            assert_eq!(
                !denied(&l.grants, &m, Permission::Network),
                network_allowed,
                "{}",
                m.version
            );
            assert_eq!(
                l.signed_origins,
                vec![dn_addon_consent::load::GrantedOrigin {
                    origin: OriginId::mcp("google-gmail").unwrap(),
                    cloud: true
                }]
            );
        }
    }
}
