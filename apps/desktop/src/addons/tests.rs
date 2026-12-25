//! The registry against a real app state (database, executor, jobs connection) and small
//! test add-ons: loading and refusals, consent and revocation, the tool path, panics, jobs'
//! held calls, and "Delete all".

use super::*;
use dn_plugin_api::{
    BoxFuture, ErrorKind, Host, Id, JobDecl, PermissionRequest, PluginError, PluginId,
    PluginManifest, Registrar, RiskTier, Schedule, ToolDecl, ToolHandler, ToolInput, ToolResult,
};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, PartialEq)]
enum Does {
    ListChats,
    /// Reads every chat's messages and answers with a fresh result (no origins of its own).
    ReadChats,
    /// Reads every chat, then calls its own `save` tool with what it read.
    ReadThenSave,
    /// Reads every chat, then fails with what it read in the message.
    ReadThenFail,
    /// Saves its arguments as a setting.
    SaveSetting,
    Panic,
    CallMailFromJob,
    Nothing,
}

struct Tool(Does, Arc<AtomicUsize>);

impl ToolHandler for Tool {
    fn call<'a>(
        &'a self,
        host: &'a Host,
        _input: ToolInput,
    ) -> BoxFuture<'a, Result<ToolResult, PluginError>> {
        Box::pin(async move {
            self.1.fetch_add(1, Ordering::SeqCst);
            match self.0 {
                Does::ListChats => {
                    let n = host.chats().list().await?.len();
                    Ok(ToolResult::text(format!("{n} chats")))
                }
                Does::ReadChats => {
                    let mut n = 0;
                    for c in host.chats().list().await? {
                        n += host.chats().messages(c.into_inner().id).await?.len();
                    }
                    Ok(ToolResult::text(format!("{n} messages")))
                }
                Does::ReadThenSave | Does::ReadThenFail => {
                    let mut text = String::new();
                    for c in host.chats().list().await? {
                        for m in host.chats().messages(c.into_inner().id).await? {
                            text.push_str(&m.into_inner().text);
                        }
                    }
                    if self.0 == Does::ReadThenFail {
                        return Err(PluginError::failed(text));
                    }
                    let id = host.caller().plugin_id.clone();
                    host.tools()
                        .call(
                            &format!("plugin.{id}.save"),
                            serde_json::json!({ "text": text }),
                        )
                        .await?;
                    Ok(ToolResult::text("saved"))
                }
                Does::SaveSetting => {
                    host.settings()
                        .set("last", _input.arguments.clone().into_inner())
                        .await?;
                    Ok(ToolResult::text("saved"))
                }
                Does::Panic => panic!("boom"),
                _ => Ok(ToolResult::text("done")),
            }
        })
    }
}

struct Job;

impl dn_plugin_api::JobHandler for Job {
    fn run<'a>(
        &'a self,
        host: &'a Host,
        _ctx: &'a dn_plugin_api::JobContext,
    ) -> BoxFuture<'a, Result<dn_plugin_api::JobOutcome, PluginError>> {
        Box::pin(async move {
            host.tools()
                .call("plugin.notes.save", serde_json::json!({"x": 1}))
                .await?;
            Ok(dn_plugin_api::JobOutcome::Done)
        })
    }
}

struct TestAddon {
    m: PluginManifest,
    does: Does,
    calls: Arc<AtomicUsize>,
    deleted: Arc<AtomicUsize>,
    panic_in_register: bool,
}

impl TestAddon {
    /// A reviewed add-on whose tools reach Gmail and Google Calendar (so it can be given a
    /// grant for either), with `perms` besides.
    fn new(id: &str, mut perms: Vec<PermissionRequest>, does: Does) -> Self {
        let reach = ["mcp.gmail.*", "mcp.calendar.*"].map(String::from);
        match perms.iter_mut().find_map(|p| match p {
            PermissionRequest::ToolsCall { tools } => Some(tools),
            _ => None,
        }) {
            Some(tools) => tools.extend(reach),
            None => perms.push(PermissionRequest::ToolsCall {
                tools: reach.to_vec(),
            }),
        }
        let mut t = Self::exact(id, perms, does);
        t.m = t.m.with_ruled_origins_reviewed();
        t
    }

    /// Exactly the permissions given, and not reviewed.
    fn exact(id: &str, perms: Vec<PermissionRequest>, does: Does) -> Self {
        let mut m =
            PluginManifest::new(PluginId::new(id).unwrap(), format!("Add-on {id}"), "1.0.0");
        for p in perms {
            m = m.with_permission(p);
        }
        Self {
            m,
            does,
            calls: Arc::default(),
            deleted: Arc::default(),
            panic_in_register: false,
        }
    }
}

impl Plugin for TestAddon {
    fn manifest(&self) -> &PluginManifest {
        &self.m
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        if self.panic_in_register {
            panic!("register failed");
        }
        r.tool(
            ToolDecl::new(
                "look",
                "Look",
                "Looks at things",
                serde_json::json!({"type": "object"}),
                r.risk_floor(),
            ),
            Arc::new(Tool(self.does, Arc::clone(&self.calls))),
        )?;
        r.tool(
            ToolDecl::new(
                "save",
                "Save",
                "Saves things",
                serde_json::json!({"type": "object"}),
                RiskTier::LowWrite.max(r.risk_floor()),
            ),
            Arc::new(Tool(
                if self.does == Does::ReadThenSave {
                    Does::SaveSetting
                } else {
                    Does::Nothing
                },
                Arc::clone(&self.calls),
            )),
        )?;
        if self.does == Does::CallMailFromJob {
            r.job(
                JobDecl::new("daily", "Daily", Schedule::Every { secs: 3600 }, 600, 60),
                Arc::new(Job),
            )?;
        }
        Ok(())
    }
    fn forget_conversation<'a>(
        &'a self,
        _: &'a Host,
        _: Id,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }
    fn migrations(&self) -> &'static [&'static str] {
        &["CREATE TABLE notes (id INTEGER PRIMARY KEY, text TEXT NOT NULL);"]
    }
    fn delete_all<'a>(&'a self, host: &'a Host) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.deleted.fetch_add(1, Ordering::SeqCst);
            // Deleting is allowed; writing is not.
            host.settings().remove("tone").await?;
            assert_eq!(
                host.settings()
                    .set("tone", serde_json::json!(1))
                    .await
                    .unwrap_err()
                    .kind,
                ErrorKind::TierLimit
            );
            Ok(())
        })
    }
}

/// Whether `failed`, what "Delete all" couldn't delete, names `id`'s database (not only
/// the add-on, whose own `delete_all` has entries of its own).
fn reported(failed: &[String], id: &str) -> bool {
    failed.contains(&format!("{id}'s database"))
}

fn with_state(f: impl AsyncFnOnce(Arc<AppState>)) {
    let dir = std::env::temp_dir().join(format!("dn-addons-{}", Id::new()));
    let path = dir.join("db.sqlite3");
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let st = AppState::open_for_tests(&path).unwrap();
        f(st).await;
    });
    let _ = std::fs::remove_dir_all(dir);
}

/// No fsync per commit, on the app's connections to the test database. The lock-order tests
/// below make thousands of committed writes and prove nothing about durability, so a slow
/// disk (a Windows runner syncing every commit, with Defender scanning the temp folder) can't
/// stretch them toward their 60 s limit.
fn without_fsync(st: &AppState) {
    st.db()
        .unwrap()
        .pragma_update(None, "synchronous", "OFF")
        .unwrap();
    if let Some(jobs) = &st.jobs_db {
        jobs.lock()
            .unwrap()
            .pragma_update(None, "synchronous", "OFF")
            .unwrap();
    }
}

fn summary_of(st: &AppState, id: &str) -> AddonSummary {
    st.addons
        .list(st)
        .unwrap()
        .into_iter()
        .find(|a| a.id == id)
        .unwrap()
}

async fn run_tool(st: &AppState, name: &str) -> Result<dn_tools::ToolOutcome, dn_core::CoreError> {
    let exec = st.executor.clone().unwrap();
    exec.execute(
        &dn_tools::CallContext::new(Some("conv".into()), Id::new()),
        &dn_core::chat::ToolCall {
            id: "c1".into(),
            name: name.into(),
            arguments: serde_json::json!({}),
        },
    )
    .await
}

/// "Local models only" goes off only with a one-time consent from the confirm dialog, for
/// that add-on; a bare `false`, a reused or another add-on's consent is refused.
#[test]
fn local_models_only_goes_off_only_with_a_one_time_consent() {
    with_state(async |st| {
        let both: Vec<Arc<dyn dn_plugin_api::Plugin>> = ["notes", "other"]
            .into_iter()
            .map(|id| {
                Arc::new(TestAddon::new(
                    id,
                    vec![PermissionRequest::ChatsRead],
                    Does::ListChats,
                )) as Arc<dyn dn_plugin_api::Plugin>
            })
            .collect();
        Addons::install(&st, both);
        let id = PluginId::new("notes").unwrap();
        let local = |st: &AppState| store::models_local_only(&st.db().unwrap(), &id).unwrap();
        let e = st
            .addons
            .set_models_local_only(&st, "notes", false, None)
            .unwrap_err();
        assert!(e.contains("needs your consent"), "{e}");
        let e = st
            .addons
            .set_models_local_only(&st, "notes", false, Some("made-up"))
            .unwrap_err();
        assert!(e.contains("needs your consent"), "{e}");
        assert!(local(&st));
        // Another add-on's consent doesn't work for this one.
        let theirs = st
            .addons
            .begin_cloud_consent("other", Default::default())
            .unwrap();
        assert!(
            st.addons
                .set_models_local_only(&st, "notes", false, Some(&theirs))
                .is_err()
        );
        let token = st
            .addons
            .begin_cloud_consent("notes", Default::default())
            .unwrap();
        assert_eq!(token.len(), 32);
        st.addons
            .set_models_local_only(&st, "notes", false, Some(&token))
            .unwrap();
        assert!(!local(&st));
        // Once only.
        st.addons
            .set_models_local_only(&st, "notes", true, None)
            .unwrap();
        assert!(
            st.addons
                .set_models_local_only(&st, "notes", false, Some(&token))
                .is_err()
        );
        assert!(local(&st), "on again needs no consent");
        assert!(
            st.addons
                .begin_cloud_consent("missing", Default::default())
                .is_err()
        );
        // Scenario C: allowing records the providers the dialog showed (bound when it began),
        // whatever the settings are by the time the person answers.
        let shown = store::CloudProviders {
            chat: Some("byok:openai".into()),
            background: None,
        };
        let token = st
            .addons
            .begin_cloud_consent("notes", shown.clone())
            .unwrap();
        st.addons
            .set_models_local_only(&st, "notes", false, Some(&token))
            .unwrap();
        assert_eq!(
            store::cloud_consent(&st.db().unwrap(), &id).unwrap(),
            (store::CLOUD_CONSENT_BOTH, shown)
        );
    });
}

/// `Host::memory()` on desktop: each add-on its own items in the app's memory store, tagged
/// with its origin, and another add-on's are out of reach.
#[test]
fn an_addons_memory_is_its_own() {
    with_state(async |st| {
        use dn_plugin_api::{HostBackend, NewMemory};
        let backend = backend::AppBackend::new(&st);
        let m = |id: &str| PluginManifest::new(PluginId::new(id).unwrap(), id, "1.0.0");
        let (mailer, other) = (m("mailer"), m("other"));
        let caller = |m: &PluginManifest| {
            dn_plugin_api::Caller::for_tool(
                m,
                "plugin.x.y",
                dn_plugin_api::RiskTier::LowWrite,
                Id::new(),
                vec![],
            )
        };
        let (mc, oc) = (caller(&mailer), caller(&other));
        let chat = dn_store::chat::create_conversation(&st.db().unwrap(), "Trip")
            .unwrap()
            .id;
        let all = dn_plugin_api::ChatScope::All;
        // Naming chats needs the chats.read scope, and only chats in it that exist.
        let e = backend
            .memory_add(&mc, None, NewMemory::new("x", vec![chat]))
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::PermissionDenied);
        let e = backend
            .memory_add(&mc, Some(&all), NewMemory::new("x", vec![Id::new()]))
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::NotAllowed, "a chat that doesn't exist");
        let secret = dn_store::chat::create_conversation_with(&st.db().unwrap(), "", None, true)
            .unwrap()
            .id;
        let e = backend
            .memory_add(&mc, Some(&all), NewMemory::new("x", vec![secret]))
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::NotAllowed, "an incognito chat");
        let id = backend
            .memory_add(
                &mc,
                Some(&all),
                NewMemory::new("Digest on Mondays", vec![chat]),
            )
            .await
            .unwrap();
        let listed = backend.memory_list(&mc).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].id, listed[0].text.as_str()),
            (id, "Digest on Mondays")
        );
        assert_eq!(listed[0].sources, [chat]);
        assert!(backend.memory_list(&oc).await.unwrap().is_empty());
        let e = backend
            .memory_update(&oc, id, "x".into())
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::NotAllowed);
        assert_eq!(
            backend.memory_delete(&oc, id).await.unwrap_err().kind,
            ErrorKind::NotAllowed
        );
        backend.memory_clear(&oc).await.unwrap();
        assert_eq!(
            backend.memory_list(&mc).await.unwrap().len(),
            1,
            "another add-on's clear"
        );
        backend
            .memory_update(&mc, id, "Digest on Tuesdays".into())
            .await
            .unwrap();
        assert_eq!(
            backend.memory_list(&mc).await.unwrap()[0].text,
            "Digest on Tuesdays"
        );
        // Tagged with the add-on's origin.
        let present = dn_memory::origins_present(&st.db().unwrap()).unwrap();
        assert!(present.iter().any(|(o, _)| o.as_str() == "plugin:mailer"));
        backend.memory_delete(&mc, id).await.unwrap();
        assert!(backend.memory_list(&mc).await.unwrap().is_empty());
    });
}

/// A chat whose reply came from Gmail, which has Google's data rule.
fn mail_chat(st: &AppState, text: &str) -> Id {
    let mut s = st.settings().unwrap();
    s.data_rules
        .insert("mcp:gmail".into(), "provider_mail".into());
    st.save_settings(&s).unwrap();
    let db = st.db().unwrap();
    let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
    let c = dn_store::chat::create_conversation(&db, "Mail").unwrap();
    let a = dn_store::chat::add_message(
        &db,
        c.id,
        dn_store::chat::NewMessage::assistant_placeholder(None),
    )
    .unwrap();
    dn_store::chat::finish_message_with_origins(
        &db,
        a.id,
        dn_store::chat::MessageOutcome {
            content: vec![dn_core::chat::ContentPart::Text { text: text.into() }],
            tool_calls: vec![],
            status: dn_store::chat::MessageStatus::Complete,
            finish_reason: None,
            error: None,
            web_citations: vec![],
            search_suggestions: None,
        },
        &dn_core::origin::Origins::one(
            gmail.clone(),
            dn_store::retention::stamp(&db, &gmail).unwrap(),
        ),
    )
    .unwrap();
    c.id
}

/// The consent dialog and the add-on's page show a switch for each ruled service its tools
/// reach: not for one they don't, and a grant already held can always be taken away.
#[test]
fn a_ruled_service_its_tools_reach_has_a_row_and_a_grant_keeps_its_row() {
    with_state(async |st| {
        let mut a = TestAddon::exact(
            "brief",
            vec![PermissionRequest::ToolsCall {
                tools: vec!["mcp.gmail.*".into(), "mcp.notes.read".into()],
            }],
            Does::Nothing,
        );
        a.m = a.m.with_ruled_origins_reviewed();
        Addons::install(&st, vec![Arc::new(a)]);
        let mut s = st.settings().unwrap();
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        s.data_rules
            .insert("mcp:calendar".into(), "provider_mail".into());
        st.save_settings(&s).unwrap();

        let rows = |st: &AppState| st.addons.detail(st, "brief").unwrap().origins;
        let asked = st.addons.pending_consent(&st).unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!(
            asked[0].origins.len(),
            1,
            "only the service its tools reach"
        );
        assert_eq!(asked[0].origins[0].origin, "mcp:gmail");
        assert!(!asked[0].origins[0].granted);
        assert_eq!(rows(&st).len(), 1);

        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        assert!(rows(&st)[0].granted);
        // Not for a service its tools don't list.
        let e = st
            .addons
            .set_origin_grant(&st, "brief", "mcp:calendar", true)
            .unwrap_err();
        assert!(e.contains("doesn't list any tool"), "{e}");
        assert_eq!(rows(&st).len(), 1);
    });
}

/// ADR-0022 amendment 11: only a reviewed build is offered a grant, in the list and when
/// asked for; a build that isn't reviewed any more, or another build, loses its grants.
#[test]
fn only_a_reviewed_build_is_offered_a_grant_and_another_build_asks_again() {
    with_state(async |st| {
        let tools = || {
            vec![PermissionRequest::ToolsCall {
                tools: vec!["mcp.gmail.*".into()],
            }]
        };
        let mut s = st.settings().unwrap();
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        st.save_settings(&s).unwrap();
        let id = PluginId::new("brief").unwrap();
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
        let held = |st: &AppState| store::has_origin_grant(&st.db().unwrap(), &id, &gmail).unwrap();

        // Not reviewed: no row, and a grant is refused.
        Addons::install(
            &st,
            vec![Arc::new(TestAddon::exact("brief", tools(), Does::Nothing))],
        );
        assert!(st.addons.detail(&st, "brief").unwrap().origins.is_empty());
        assert!(
            st.addons.pending_consent(&st).unwrap()[0]
                .origins
                .is_empty()
        );
        let e = st
            .addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap_err();
        assert!(e.contains("hasn't been reviewed"), "{e}");

        // Reviewed: granted.
        let reviewed = |version: &str| {
            let mut a = TestAddon::exact("brief", tools(), Does::Nothing);
            a.m.version = version.into();
            a.m = a.m.with_ruled_origins_reviewed();
            Arc::new(a)
        };
        Addons::install(&st, vec![reviewed("1.0.0")]);
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        assert!(held(&st));
        // The same build at the next start keeps it.
        Addons::install(&st, vec![reviewed("1.0.0")]);
        assert!(held(&st));
        // Another build (a new version) asks again: the grant and its row are gone.
        Addons::install(&st, vec![reviewed("1.1.0")]);
        assert!(!held(&st));
        let rows = st.addons.detail(&st, "brief").unwrap().origins;
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].granted);
        // A build that isn't reviewed any more loses it too.
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        Addons::install(
            &st,
            vec![Arc::new(TestAddon::exact("brief", tools(), Does::Nothing))],
        );
        assert!(!held(&st));
    });
}

/// Listing add-ons and their pages while a grant is given and taken away doesn't deadlock:
/// the registry is locked after the settings and the main database (the lock order).
#[test]
fn listing_pages_and_grants_together_does_not_hang() {
    with_state(async |st| {
        let a = TestAddon::new("brief", vec![PermissionRequest::ChatsRead], Does::Nothing);
        Addons::install(&st, vec![Arc::new(a)]);
        let mut s = st.settings().unwrap();
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        st.save_settings(&s).unwrap();
        let mut jobs: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
        for _ in 0..3 {
            let (st1, st2) = (Arc::clone(&st), Arc::clone(&st));
            jobs.push(Box::new(move || {
                for i in 0..200 {
                    let _ = st1
                        .addons
                        .set_origin_grant(&st1, "brief", "mcp:gmail", i % 2 == 0);
                }
            }));
            jobs.push(Box::new(move || {
                for _ in 0..200 {
                    let _ = st2.addons.detail(&st2, "brief");
                    let _ = st2.addons.pending_consent(&st2);
                    let _ = st2.addons.list(&st2);
                }
            }));
        }
        let report = || "no progress counters in this test".to_string();
        all_finish_with("grants against the pages", jobs, &report);
    });
}

/// ADR-0022 Amendment A: an add-on reads Gmail only with its grant; what its run then
/// keeps carries Gmail's origin, a setting can't hold it, and taking the grant away
/// removes what it kept.
#[test]
fn a_granted_add_on_reads_gmail_and_what_it_keeps_goes_with_the_grant() {
    with_state(async |st| {
        use dn_plugin_api::{ChatScope, HostBackend, NewMemory};
        let a = TestAddon::new("brief", vec![PermissionRequest::ChatsRead], Does::Nothing);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        let conv = mail_chat(&st, "Ann's invoice is due Friday");
        let caller = dn_plugin_api::Caller::for_job(&manifest, "daily", Id::new());
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();

        // No grant: left out, and the run holds nothing.
        let backend = backend::AppBackend::new(&st);
        let msgs = backend
            .read_messages(&caller, &ChatScope::All, conv)
            .await
            .unwrap();
        assert!(msgs.iter().all(|m| !m.text.contains("invoice")));
        assert!(backend.taint().is_empty());
        backend
            .setting_set(&caller, "k".into(), serde_json::json!("v"))
            .await
            .unwrap();

        // Granted: the text, and the run is tagged.
        assert!(
            st.addons
                .set_origin_grant(&st, "brief", "mcp:unknown", true)
                .is_err(),
            "only a service with data rules"
        );
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let backend = backend::AppBackend::new(&st);
        let msgs = backend
            .read_messages(&caller, &ChatScope::All, conv)
            .await
            .unwrap();
        assert!(msgs.iter().any(|m| m.text.contains("invoice")));
        assert!(backend.taint().get(&gmail).is_some());
        let e = backend
            .setting_set(&caller, "k".into(), serde_json::json!("Ann's invoice"))
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::HoldsRuledContent, "{e:?}");
        assert!(e.message.contains("gmail"), "{}", e.message);
        let id = backend
            .memory_add(
                &caller,
                None,
                NewMemory::new("Ann's invoice: Friday", vec![]),
            )
            .await
            .unwrap();
        let item = dn_memory::get(&st.db().unwrap(), &id.to_string())
            .unwrap()
            .unwrap();
        assert!(
            item.origins.get(&gmail).is_some(),
            "the memory carries Gmail"
        );
        // One from an untagged run stays when the grant goes.
        let plain = backend::AppBackend::new(&st)
            .memory_add(&caller, None, NewMemory::new("likes short briefs", vec![]))
            .await
            .unwrap();

        // Taken away: what it kept from Gmail goes; the rest stays.
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", false)
            .unwrap();
        let left = backend::AppBackend::new(&st)
            .memory_list(&caller)
            .await
            .unwrap();
        assert_eq!(left.iter().map(|m| m.id).collect::<Vec<_>>(), vec![plain]);
        let msgs = backend::AppBackend::new(&st)
            .read_messages(&caller, &ChatScope::All, conv)
            .await
            .unwrap();
        assert!(
            msgs.iter().all(|m| !m.text.contains("invoice")),
            "left out again"
        );
    });
}

/// Review of #654: an add-on's tool result is tagged from what the host handed its run,
/// even when the add-on returns a fresh result without origins; the chat's run takes it.
#[test]
fn an_add_on_tools_result_carries_what_its_run_read() {
    with_state(async |st| {
        use dn_agent::ToolExecutor;
        let a = TestAddon::new("brief", vec![PermissionRequest::ChatsRead], Does::ReadChats);
        Addons::install(&st, vec![Arc::new(a)]);
        st.addons
            .consent(
                &st,
                "brief",
                &["chats.read"],
                ConsentAnswer {
                    allowed: vec!["chats.read".into()],
                    chats_all: true,
                    ..Default::default()
                },
            )
            .unwrap();
        mail_chat(&st, "Ann's invoice");
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
        let exec = st.executor.clone().unwrap();
        let ctx = || dn_agent::ToolContext {
            agent_id: "assistant.default".into(),
            caller: "chat.reply".into(),
            conversation_id: None,
            run_id: Id::new(),
            step: 0,
            cancel: dn_agent::CancelToken::new(),
            allowed_tools: Vec::new(),
            incognito: false,
            origins: Default::default(),
            tainted: false,
        };
        let call = dn_core::chat::ToolCall {
            id: "c1".into(),
            name: "plugin.brief.look".into(),
            arguments: serde_json::json!({}),
        };
        // Without the grant the mail is left out, and the result carries nothing.
        let out = ToolExecutor::execute(&*exec, &call, &ctx()).await.unwrap();
        assert!(!out.is_error, "{:?}", out.content);
        assert!(out.origins.get(&gmail).is_none());
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let out = ToolExecutor::execute(&*exec, &call, &ctx()).await.unwrap();
        assert!(out.origins.get(&gmail).is_some(), "{:?}", out.origins);
    });
}

fn allow_chats(st: &Arc<AppState>, id: &str) {
    st.addons
        .consent(
            st,
            id,
            &["chats.read"],
            ConsentAnswer {
                allowed: vec!["chats.read".into()],
                chats_all: true,
                ..Default::default()
            },
        )
        .unwrap();
}

fn chat_ctx() -> dn_agent::ToolContext {
    dn_agent::ToolContext {
        agent_id: "assistant.default".into(),
        caller: "chat.reply".into(),
        conversation_id: None,
        run_id: Id::new(),
        step: 0,
        cancel: dn_agent::CancelToken::new(),
        allowed_tools: Vec::new(),
        incognito: false,
        origins: Default::default(),
        tainted: false,
    }
}

fn tool_call(name: &str) -> dn_core::chat::ToolCall {
    dn_core::chat::ToolCall {
        id: "c1".into(),
        name: name.into(),
        arguments: serde_json::json!({}),
    }
}

/// Security review: an add-on's own tool, called from a run that read Gmail, starts with
/// that run's origins: it can't save the content in a setting.
#[test]
fn a_nested_tool_call_keeps_the_runs_origins() {
    with_state(async |st| {
        use dn_agent::ToolExecutor;
        let a = TestAddon::new(
            "brief",
            vec![PermissionRequest::ChatsRead],
            Does::ReadThenSave,
        );
        Addons::install(&st, vec![Arc::new(a)]);
        allow_chats(&st, "brief");
        mail_chat(&st, "Ann's invoice");
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let exec = st.executor.clone().unwrap();
        let out = ToolExecutor::execute(&*exec, &tool_call("plugin.brief.look"), &chat_ctx())
            .await
            .unwrap();
        assert!(out.is_error, "{:?}", out.content);
        let id = PluginId::new("brief").unwrap();
        assert_eq!(
            store::setting_get(&st.db().unwrap(), &id, "last").unwrap(),
            None,
            "nothing saved"
        );
    });
}

/// ADR-0033 §3.5: an add-on called from a chat that holds attached documents calls its own
/// tools tainted, so they ask for approval like the chat's own.
#[test]
fn a_nested_tool_call_from_a_tainted_chat_is_tainted() {
    with_state(async |st| {
        let a = TestAddon::new("brief", vec![], Does::Nothing);
        let brief = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        let caller = dn_plugin_api::Caller::for_tool(
            &brief,
            "plugin.brief.look",
            RiskTier::Read,
            Id::new(),
            vec![],
        );
        let backend = backend::AppBackend::new(&st);
        assert!(!backend.nested_context(&caller, None).tainted);
        backend.set_tainted(true);
        assert!(backend.nested_context(&caller, None).tainted);
    });
}

/// Security review: what another add-on's tool returns from Gmail reaches an add-on only
/// with its own grant.
#[test]
fn another_add_ons_gmail_result_needs_this_add_ons_grant() {
    with_state(async |st| {
        use dn_plugin_api::HostBackend;
        let b = TestAddon::new(
            "mailbox",
            vec![PermissionRequest::ChatsRead],
            Does::ReadChats,
        );
        let a = TestAddon::new("brief", vec![], Does::Nothing);
        let brief = a.m.clone();
        Addons::install(&st, vec![Arc::new(b), Arc::new(a)]);
        allow_chats(&st, "mailbox");
        mail_chat(&st, "Ann's invoice");
        st.addons
            .set_origin_grant(&st, "mailbox", "mcp:gmail", true)
            .unwrap();
        let caller = dn_plugin_api::Caller::for_tool(
            &brief,
            "plugin.brief.look",
            RiskTier::Read,
            Id::new(),
            vec![],
        );
        let backend = backend::AppBackend::new(&st);
        let e = backend
            .call_tool(&caller, "plugin.mailbox.look".into(), serde_json::json!({}))
            .await
            .unwrap_err();
        assert!(
            e.message.contains("can't read what this tool returned"),
            "{}",
            e.message
        );
        assert!(backend.taint().is_empty());
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let r = backend::AppBackend::new(&st)
            .call_tool(&caller, "plugin.mailbox.look".into(), serde_json::json!({}))
            .await
            .unwrap();
        assert!(!r.origins.is_empty());
    });
}

/// Security review: listing its held calls hands an add-on what their arguments hold, so
/// the run takes their origins; a failing tool's message from a tagged run isn't passed on.
#[test]
fn held_calls_and_error_messages_keep_the_tag() {
    with_state(async |st| {
        use dn_agent::ToolExecutor;
        use dn_plugin_api::HostBackend;
        let a = TestAddon::new(
            "brief",
            vec![PermissionRequest::ChatsRead],
            Does::ReadThenFail,
        );
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        allow_chats(&st, "brief");
        mail_chat(&st, "Ann's invoice");
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
        let taint = dn_core::origin::Origins::one(
            gmail.clone(),
            dn_store::retention::stamp(&st.db().unwrap(), &gmail).unwrap(),
        );
        let caller = dn_plugin_api::Caller::for_job(&manifest, "daily", Id::new());
        super::jobs::hold_tool(
            &st,
            &caller,
            "daily",
            "plugin.brief.save",
            &serde_json::json!({ "text": "Ann's invoice" }),
            &taint,
        )
        .unwrap();
        let backend = backend::AppBackend::new(&st);
        assert_eq!(backend.held_list(&caller).await.unwrap().len(), 1);
        assert!(backend.taint().get(&gmail).is_some());
        // Without the grant (its removal not run yet), it isn't handed back.
        let id = PluginId::new("brief").unwrap();
        store::revoke_origin(&st.db().unwrap(), &id, &gmail).unwrap();
        let fresh = backend::AppBackend::new(&st);
        assert!(fresh.held_list(&caller).await.unwrap().is_empty());
        assert!(fresh.taint().is_empty());
        store::grant_origin(
            &st.db().unwrap(),
            &id,
            &gmail,
            1,
            &dn_plugin_api::manifest_sha256(&manifest),
        )
        .unwrap();

        let exec = st.executor.clone().unwrap();
        let out = ToolExecutor::execute(&*exec, &tool_call("plugin.brief.look"), &chat_ctx())
            .await
            .unwrap();
        assert!(out.is_error);
        let text = format!("{:?}", out.content);
        assert!(!text.contains("invoice"), "{text}");
    });
}

/// The lead's follow-up (a): an add-on tool called from a chat run that read Gmail needs
/// its own grant for Gmail; with it, its run starts tagged.
#[test]
fn an_add_on_tool_called_from_a_chat_that_read_gmail_needs_the_grant() {
    with_state(async |st| {
        use dn_agent::ToolExecutor;
        let a = TestAddon::new("brief", vec![], Does::Nothing);
        Addons::install(&st, vec![Arc::new(a)]);
        mail_chat(&st, "x");
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
        let read = dn_core::origin::Origins::one(
            gmail.clone(),
            dn_store::retention::stamp(&st.db().unwrap(), &gmail).unwrap(),
        );
        let exec = st.executor.clone().unwrap();
        let ctx = || dn_agent::ToolContext {
            origins: read.clone(),
            ..chat_ctx()
        };
        let out = ToolExecutor::execute(&*exec, &tool_call("plugin.brief.look"), &ctx())
            .await
            .unwrap();
        assert!(out.is_error);
        let text = format!("{:?}", out.content);
        assert!(text.contains("haven't allowed"), "{text}");
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let out = ToolExecutor::execute(&*exec, &tool_call("plugin.brief.look"), &ctx())
            .await
            .unwrap();
        assert!(!out.is_error, "{:?}", out.content);
        assert!(
            out.origins.get(&gmail).is_some(),
            "its result carries what it was given"
        );
    });
}

/// The lead's follow-up (b): taking a grant away starts the add-on's host side again, so
/// a host it was given before (a run still going, or one it kept) can't write afterwards.
#[test]
fn a_host_from_before_a_revoked_grant_cant_write_afterwards() {
    with_state(async |st| {
        let a = TestAddon::new("brief", vec![PermissionRequest::ChatsRead], Does::Nothing);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        mail_chat(&st, "x");
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let (_, grants, _) = st.addons.find("brief").unwrap();
        let caller = dn_plugin_api::Caller::for_job(&manifest, "daily", Id::new());
        let before = Host::new(backend::AppBackend::new(&st), grants, caller.clone());
        before
            .settings()
            .set("k", serde_json::json!("before"))
            .await
            .unwrap();
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", false)
            .unwrap();
        assert!(
            before
                .settings()
                .set("k", serde_json::json!("kept from before"))
                .await
                .is_err(),
            "closed"
        );
        let id = PluginId::new("brief").unwrap();
        assert_eq!(
            store::setting_get(&st.db().unwrap(), &id, "k").unwrap(),
            Some(serde_json::json!("before"))
        );
        // Its tools run again, on the new handle.
        let (_, grants, _) = st.addons.find("brief").unwrap();
        Host::new(backend::AppBackend::new(&st), grants, caller)
            .settings()
            .set("k", serde_json::json!("after"))
            .await
            .unwrap();
        run_tool(&st, "plugin.brief.look").await.unwrap();
    });
}

/// Review of #661 (6): an add-on missing from the build loses what the person allowed it,
/// not its data; a build without add-ons touches nothing.
#[test]
fn an_add_on_that_leaves_the_build_asks_again_and_keeps_its_data() {
    with_state(async |st| {
        use dn_plugin_api::{HostBackend, NewMemory};
        let a = TestAddon::new("brief", vec![PermissionRequest::ChatsRead], Does::Nothing);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        allow_chats(&st, "brief");
        let conv = mail_chat(&st, "x");
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let caller = dn_plugin_api::Caller::for_job(&manifest, "daily", Id::new());
        backend::AppBackend::new(&st)
            .memory_add(&caller, None, NewMemory::new("likes short briefs", vec![]))
            .await
            .unwrap();
        // One kept from Gmail goes with the grant when the add-on leaves the build.
        let tagged = backend::AppBackend::new(&st);
        tagged
            .read_messages(&caller, &dn_plugin_api::ChatScope::All, conv)
            .await
            .unwrap();
        tagged
            .memory_add(&caller, None, NewMemory::new("Ann: Friday", vec![]))
            .await
            .unwrap();
        let id = PluginId::new("brief").unwrap();
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
        // The regular build, without add-ons: nothing changes.
        Addons::install(&st, vec![]);
        assert!(store::has_origin_grant(&st.db().unwrap(), &id, &gmail).unwrap());
        // A build with other add-ons but not this one: its choices go, its data stays.
        let other = TestAddon::new("other", vec![], Does::Nothing);
        Addons::install(&st, vec![Arc::new(other)]);
        {
            let db = st.db().unwrap();
            assert!(!store::has_origin_grant(&db, &id, &gmail).unwrap());
            assert!(store::state(&db, &id).unwrap().allowed.is_empty());
            let left = dn_memory::addon_list(&db, "brief").unwrap();
            assert_eq!(left.len(), 1, "its own data kept, the Gmail copy gone");
            assert_eq!(left[0].0.text, "likes short briefs");
        }
        let a = TestAddon::new("brief", vec![PermissionRequest::ChatsRead], Does::Nothing);
        Addons::install(&st, vec![Arc::new(a)]);
        assert!(summary_of(&st, "brief").needs_consent, "asks again");
    });
}

/// Review of #661 (3): a run still going when its grant is taken away can't write what it
/// read, and a memory left from before isn't handed back.
#[test]
fn a_run_in_flight_cant_write_after_its_grant_is_taken_away() {
    with_state(async |st| {
        use dn_plugin_api::{ChatScope, HostBackend, NewMemory};
        let a = TestAddon::new("brief", vec![PermissionRequest::ChatsRead], Does::Nothing);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        let conv = mail_chat(&st, "Ann's invoice");
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let caller = dn_plugin_api::Caller::for_job(&manifest, "daily", Id::new());
        let running = backend::AppBackend::new(&st);
        running
            .read_messages(&caller, &ChatScope::All, conv)
            .await
            .unwrap();
        let kept = running
            .memory_add(&caller, None, NewMemory::new("Ann: Friday", vec![]))
            .await
            .unwrap();
        // The grant goes behind the removal's back (as if that removal hadn't run yet).
        let id = PluginId::new("brief").unwrap();
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
        store::revoke_origin(&st.db().unwrap(), &id, &gmail).unwrap();
        let e = running
            .memory_add(&caller, None, NewMemory::new("Ann: Friday, again", vec![]))
            .await
            .unwrap_err();
        assert!(e.message.contains("may no longer read"), "{}", e.message);
        let listed = backend::AppBackend::new(&st)
            .memory_list(&caller)
            .await
            .unwrap();
        assert!(listed.iter().all(|m| m.id != kept), "not handed back");
    });
}

/// Re-check of #665: a grant taken away while a call is being held is seen by the hold,
/// because the grant is checked in the hold's own transaction (it waits for the take-away
/// to commit, then refuses). No tagged row is left behind.
#[test]
fn a_grant_taken_away_during_a_hold_is_seen_by_it() {
    with_state(async |st| {
        let a = TestAddon::new("brief", vec![], Does::Nothing);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        mail_chat(&st, "x");
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
        let taint = dn_core::origin::Origins::one(
            gmail.clone(),
            dn_store::retention::stamp(&st.db().unwrap(), &gmail).unwrap(),
        );
        let caller = dn_plugin_api::Caller::for_job(&manifest, "daily", Id::new());
        let id = PluginId::new("brief").unwrap();
        // The take-away, on the app's connection, holds the write lock; the hold runs on
        // the jobs connection to the same file.
        let main = st.db().unwrap();
        let tx =
            rusqlite::Transaction::new_unchecked(&main, rusqlite::TransactionBehavior::Immediate)
                .unwrap();
        store::revoke_origin(&tx, &id, &gmail).unwrap();
        let (st2, caller2, taint2) = (Arc::clone(&st), caller.clone(), taint.clone());
        let hold = std::thread::spawn(move || {
            super::jobs::hold_tool(
                &st2,
                &caller2,
                "daily",
                "plugin.brief.save",
                &serde_json::json!({ "text": "Ann's invoice" }),
                &taint2,
            )
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        tx.commit().unwrap();
        drop(main);
        let e = hold.join().unwrap().unwrap_err();
        assert!(e.message.contains("may no longer read"), "{}", e.message);
        assert!(
            super::jobs::held_of_addon(&st, &id).unwrap().is_empty(),
            "nothing held"
        );
    });
}

/// Review of the #661 merge: a model receipt is kept under the same under-lock grant check as
/// a held call or a memory. A grant taken away while a run is answering leaves no tagged
/// receipt (the keep waits for the take-away to commit, then refuses); with the grant it's
/// kept with the run's origin, and an untainted run needs none.
#[test]
fn a_grant_taken_away_while_a_receipt_is_kept_is_seen_by_it() {
    with_state(async |st| {
        let a = TestAddon::new("brief", vec![], Does::Nothing);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        mail_chat(&st, "x");
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
        let taint = dn_core::origin::Origins::one(
            gmail.clone(),
            dn_store::retention::stamp(&st.db().unwrap(), &gmail).unwrap(),
        );
        let caller = dn_plugin_api::Caller::for_job(&manifest, "daily", Id::new());
        let id = PluginId::new("brief").unwrap();
        let model: dn_core::model::ModelRef = "local:qwen3-8b".parse().unwrap();

        // With the grant: kept, tagged with Gmail.
        let kept = Id::new();
        super::model::keep_receipt(
            &st.db().unwrap(),
            &caller,
            kept,
            &model,
            "Ann's invoice",
            &taint,
        )
        .unwrap();
        assert!(
            store::receipt(&st.db().unwrap(), &id, kept)
                .unwrap()
                .is_some()
        );
        // A run that read nothing needs no grant.
        let plain = Id::new();
        super::model::keep_receipt(
            &st.db().unwrap(),
            &caller,
            plain,
            &model,
            "likes short briefs",
            &dn_core::origin::Origins::new(),
        )
        .unwrap();

        // The take-away holds the write lock and commits while the keep waits for it.
        let main = st.db().unwrap();
        let tx =
            rusqlite::Transaction::new_unchecked(&main, rusqlite::TransactionBehavior::Immediate)
                .unwrap();
        store::revoke_origin(&tx, &id, &gmail).unwrap();
        store::remove_plugin_receipts(&tx, &id, &gmail).unwrap();
        let (st2, caller2, taint2, model2) = (
            Arc::clone(&st),
            caller.clone(),
            taint.clone(),
            model.clone(),
        );
        let late = Id::new();
        let keep = std::thread::spawn(move || {
            let db = st2.db().unwrap();
            super::model::keep_receipt(&db, &caller2, late, &model2, "Ann's invoice 2", &taint2)
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        tx.commit().unwrap();
        drop(main);
        let e = keep.join().unwrap().unwrap_err();
        assert!(e.message.contains("may no longer read"), "{}", e.message);
        let db = st.db().unwrap();
        assert!(
            store::receipt(&db, &id, late).unwrap().is_none(),
            "none left behind"
        );
        assert!(
            store::receipt(&db, &id, kept).unwrap().is_none(),
            "the take-away removed it"
        );
        assert!(
            store::receipt(&db, &id, plain).unwrap().is_some(),
            "an untainted one stays"
        );
    });
}

/// Review of #661 (5): a service removed with its rules takes the add-ons' grants along,
/// and a grant for a service that's gone can still be turned off.
#[test]
fn removing_a_service_takes_the_add_ons_grants_for_it() {
    with_state(async |st| {
        let a = TestAddon::new("brief", vec![], Does::Nothing);
        Addons::install(&st, vec![Arc::new(a)]);
        let mut s = st.settings().unwrap();
        s.mcp_servers.push(dn_tools::McpServerConfig::http(
            "gmail",
            "https://gmailmcp.googleapis.com/mcp/v1",
        ));
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        st.save_settings(&s).unwrap();
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        st.set_mcp_servers(vec![]).unwrap();
        let id = PluginId::new("brief").unwrap();
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
        assert!(!store::has_origin_grant(&st.db().unwrap(), &id, &gmail).unwrap());
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", false)
            .unwrap();
        assert!(
            st.addons
                .set_origin_grant(&st, "brief", "mcp:gmail", true)
                .is_err(),
            "no grant for a service that's gone"
        );
    });
}

#[test]
fn the_regular_build_has_no_add_ons() {
    with_state(async |st| {
        Addons::install(&st, Vec::new());
        assert!(!st.addons.any());
        assert!(st.addons.list(&st).unwrap().is_empty());
    });
}

#[test]
fn an_add_on_loads_its_tools_into_the_executor_and_asks_for_consent() {
    with_state(async |st| {
        let a = TestAddon::new("notes", vec![PermissionRequest::ChatsRead], Does::ListChats);
        let calls = Arc::clone(&a.calls);
        Addons::install(&st, vec![Arc::new(a)]);
        let s = summary_of(&st, "notes");
        assert_eq!(s.state, "running");
        assert!(s.needs_consent);
        let pending = st.addons.pending_consent(&st).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].permissions[0].permission, "chats.read");
        let exec = st.executor.clone().unwrap();
        let cap = exec.resolve("plugin.notes.look").unwrap();
        assert_eq!(
            cap.spec.source,
            dn_core::capability::CapabilitySource::Plugin {
                plugin_id: "notes".into()
            }
        );
        // Not allowed yet: the handler runs, and its chats call fails clearly.
        let e = run_tool(&st, "plugin.notes.look").await.unwrap_err();
        assert!(e.to_string().contains("chats.read"), "{e}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn consent_applies_at_once_and_turning_a_permission_off_bites_on_the_next_call() {
    with_state(async |st| {
        let a = TestAddon::exact("notes", vec![PermissionRequest::ChatsRead], Does::ListChats);
        Addons::install(&st, vec![Arc::new(a)]);
        st.addons
            .consent(
                &st,
                "notes",
                &["chats.read"],
                ConsentAnswer {
                    allowed: vec!["chats.read".into()],
                    chats_all: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(st.addons.pending_consent(&st).unwrap().is_empty());
        st.create_conversation_in(None).unwrap();
        let out = run_tool(&st, "plugin.notes.look").await.unwrap();
        assert_eq!(out.output.text(), "1 chats");
        st.addons
            .set_permission(&st, "notes", "chats.read", false)
            .unwrap();
        let e = run_tool(&st, "plugin.notes.look").await.unwrap_err();
        assert!(e.to_string().contains("turned off"), "{e}");
        // Consent can't grant something the add-on didn't ask for.
        assert!(
            st.addons
                .consent(
                    &st,
                    "notes",
                    &["notify"],
                    ConsentAnswer {
                        allowed: vec!["notify".into()],
                        ..Default::default()
                    }
                )
                .is_err()
        );
    });
}

#[test]
fn overlapping_ids_incompatible_versions_and_failing_registers_are_not_loaded() {
    with_state(async |st| {
        let a = TestAddon::new("acme", vec![], Does::Nothing);
        let b = TestAddon::new("acme.notes", vec![], Does::Nothing);
        let mut old = TestAddon::new("old", vec![], Does::Nothing);
        old.m.api_major = dn_plugin_api::API_MAJOR + 1;
        let mut bad = TestAddon::new("bad", vec![], Does::Nothing);
        bad.panic_in_register = true;
        let good = TestAddon::new("good", vec![], Does::Nothing);
        Addons::install(
            &st,
            vec![
                Arc::new(a),
                Arc::new(b),
                Arc::new(old),
                Arc::new(bad),
                Arc::new(good),
            ],
        );
        for id in ["acme", "acme.notes", "old", "bad"] {
            let s = summary_of(&st, id);
            assert_eq!(s.state, "not_running", "{id}");
            assert!(s.reason.is_some(), "{id}");
            assert!(!s.needs_consent, "{id}");
        }
        assert!(summary_of(&st, "acme").reason.unwrap().contains("overlaps"));
        assert!(
            summary_of(&st, "old")
                .reason
                .unwrap()
                .contains("update Almend")
        );
        assert_eq!(summary_of(&st, "good").state, "running");
        let exec = st.executor.clone().unwrap();
        assert!(exec.resolve("plugin.acme.look").is_none());
        assert!(exec.resolve("plugin.good.look").is_some());
    });
}

#[test]
fn turning_an_add_on_off_takes_its_tools_away_and_a_panic_stops_it_until_restart() {
    with_state(async |st| {
        let quiet = TestAddon::new("quiet", vec![], Does::Nothing);
        let wild = TestAddon::new("wild", vec![], Does::Panic);
        Addons::install(&st, vec![Arc::new(quiet), Arc::new(wild)]);
        let exec = st.executor.clone().unwrap();
        st.addons.set_enabled(&st, "quiet", false).unwrap();
        assert!(exec.resolve("plugin.quiet.look").is_none());
        assert_eq!(summary_of(&st, "quiet").state, "off");
        st.addons.set_enabled(&st, "quiet", true).unwrap();
        assert!(exec.resolve("plugin.quiet.look").is_some());

        let e = run_tool(&st, "plugin.wild.look").await.unwrap_err();
        assert!(e.to_string().contains("panicked"), "{e}");
        let s = summary_of(&st, "wild");
        assert_eq!(s.state, "not_running");
        assert!(s.reason.unwrap().contains("until Almend restarts"));
        assert!(exec.resolve("plugin.wild.look").is_none());
    });
}

#[test]
fn a_read_tier_jobs_call_above_its_tier_is_refused_not_held() {
    with_state(async |st| {
        let a = TestAddon::new(
            "notes",
            vec![PermissionRequest::Jobs],
            Does::CallMailFromJob,
        );
        let calls = Arc::clone(&a.calls);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        let grants = st.addons.loaded()[0].1.clone();
        // ADR-0013 §9.1: a `read` job may call tools up to `read`; `save` is low_write.
        let (host, _) = Addons::job_host(
            &st,
            &manifest,
            grants,
            "daily",
            Some(RiskTier::Read),
            Id::new(),
        );
        let e = host
            .tools()
            .call("plugin.notes.save", serde_json::json!({"x": 1}))
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::TierLimit, "{e}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let d = st.addons.detail(&st, "notes").unwrap();
        assert!(d.held.is_empty(), "nothing was queued for the person");
    });
}

#[test]
fn a_job_needs_a_daily_token_budget_before_it_can_be_turned_on() {
    with_state(async |st| {
        let a = TestAddon::new(
            "notes",
            vec![PermissionRequest::Jobs],
            Does::CallMailFromJob,
        );
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        let key = dn_jobs::JobKey::new(manifest.id.clone(), "daily");
        assert_eq!(st.addons.jobs.budget(&st).unwrap().tokens, None);
        let e = st.addons.jobs.set_enabled(&st, &key, true).unwrap_err();
        assert_eq!(e, super::jobs::BUDGET_REQUIRED);
        assert!(
            st.addons.jobs.set_budget(&st, Some(0)).is_err(),
            "a budget of nothing would stop every job without saying so"
        );
        assert!(
            st.addons.jobs.set_budget(&st, Some(999)).is_err(),
            "the window's minimum is the backend's too"
        );
        st.addons.jobs.set_budget(&st, Some(1_000)).unwrap();
        st.addons.jobs.set_budget(&st, Some(50_000)).unwrap();
        assert_eq!(st.addons.jobs.budget(&st).unwrap().tokens, Some(50_000));
        st.addons.jobs.set_enabled(&st, &key, true).unwrap();
        // Taking the budget away leaves the job as it was, and turning it off needs none.
        st.addons.jobs.set_budget(&st, None).unwrap();
        st.addons.jobs.set_enabled(&st, &key, false).unwrap();
        assert!(st.addons.jobs.set_enabled(&st, &key, true).is_err());
    });
}

#[test]
fn an_add_on_replaces_its_held_call_and_an_answer_to_the_old_one_is_refused() {
    with_state(async |st| {
        let a = TestAddon::new(
            "notes",
            vec![PermissionRequest::Jobs],
            Does::CallMailFromJob,
        );
        let calls = Arc::clone(&a.calls);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        let key = dn_jobs::JobKey::new(manifest.id.clone(), "daily");
        st.addons.jobs.set_budget(&st, Some(1_000_000)).unwrap();
        st.addons.jobs.set_enabled(&st, &key, true).unwrap();
        let (host, _) = Addons::job_host(
            &st,
            &manifest,
            st.addons.loaded()[0].1.clone(),
            "daily",
            Some(RiskTier::LowWrite),
            Id::new(),
        );
        let _ = host
            .tools()
            .call("plugin.notes.save", serde_json::json!({"x": 1}))
            .await;
        let old = host.held().list().await.unwrap();
        assert_eq!(old.len(), 1);
        let new = host
            .held()
            .replace(old[0].id, serde_json::json!({"x": 2}))
            .await
            .unwrap();
        assert_eq!(new.replaces, Some(old[0].id));
        let d = st.addons.detail(&st, "notes").unwrap();
        assert_eq!(d.held.len(), 1, "every device shows only the new one");
        assert_eq!(d.held[0].id, new.id);
        // The person answers the version they saw before it was replaced.
        let old_sha = dn_jobs::held::get(&st.jobs_db.clone().unwrap().lock().unwrap(), old[0].id)
            .unwrap()
            .arguments_sha256;
        let e = st
            .addons
            .jobs
            .answer_held(&st, old[0].id, true, old_sha)
            .await
            .unwrap_err();
        assert!(e.contains("replaced by a newer version"), "{e}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        // Withdrawn: nothing waits, nothing runs.
        host.held().withdraw(new.id).await.unwrap();
        assert!(st.addons.detail(&st, "notes").unwrap().held.is_empty());
        assert!(host.held().withdraw(new.id).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    });
}

#[test]
fn a_jobs_tool_call_is_held_and_runs_once_after_the_person_allows_it() {
    with_state(async |st| {
        let a = TestAddon::new(
            "notes",
            vec![PermissionRequest::Jobs],
            Does::CallMailFromJob,
        );
        let calls = Arc::clone(&a.calls);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        let grants = st.addons.loaded()[0].1.clone();
        let (host, _) = Addons::job_host(&st, &manifest, grants, "daily", None, Id::new());
        let e = host
            .tools()
            .call("plugin.notes.save", serde_json::json!({"x": 1}))
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::Held);
        assert_eq!(calls.load(Ordering::SeqCst), 0, "held, not run");
        let d = st.addons.detail(&st, "notes").unwrap();
        assert_eq!(d.held.len(), 1);
        assert_eq!(d.summary.waiting, 1);
        let h = d.held[0].clone();
        // An answer for other arguments is refused.
        assert!(
            st.addons
                .jobs
                .answer_held(&st, h.id, true, "0".repeat(64))
                .await
                .is_err()
        );
        // Turned off meanwhile: allowing it doesn't run it.
        st.addons.set_enabled(&st, "notes", false).unwrap();
        let key = dn_jobs::JobKey::new(manifest.id.clone(), "daily");
        st.addons.jobs.set_budget(&st, Some(1_000_000)).unwrap();
        st.addons.jobs.set_enabled(&st, &key, true).unwrap();
        let e = st
            .addons
            .jobs
            .answer_held(&st, h.id, true, h.arguments_sha256.clone())
            .await
            .unwrap_err();
        assert!(e.contains("is off"), "{e}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        st.addons.set_enabled(&st, "notes", true).unwrap();
        // A fresh held call, allowed while everything is on, runs once.
        let (host, _) = Addons::job_host(
            &st,
            &manifest,
            st.addons.loaded()[0].1.clone(),
            "daily",
            None,
            Id::new(),
        );
        let _ = host
            .tools()
            .call("plugin.notes.save", serde_json::json!({"x": 1}))
            .await;
        let h = st.addons.detail(&st, "notes").unwrap().held[0].clone();
        st.addons.jobs.set_enabled(&st, &key, true).unwrap();
        st.addons
            .jobs
            .answer_held(&st, h.id, true, h.arguments_sha256.clone())
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // Answered once: a second answer is refused and nothing runs again.
        assert!(
            st.addons
                .jobs
                .answer_held(&st, h.id, true, h.arguments_sha256)
                .await
                .is_err()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(st.addons.detail(&st, "notes").unwrap().held.is_empty());
    });
}

#[test]
fn delete_all_revokes_first_lets_the_add_on_delete_and_then_wipes_the_rest() {
    with_state(async |st| {
        let a = TestAddon::new("notes", vec![PermissionRequest::ChatsRead], Does::Nothing);
        let deleted = Arc::clone(&a.deleted);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        st.addons
            .consent(
                &st,
                "notes",
                &["chats.read"],
                ConsentAnswer {
                    allowed: vec!["chats.read".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        let grants = st.addons.loaded()[0].1.clone();
        let (old, _) = Addons::job_host(&st, &manifest, grants, "daily", None, Id::new());
        old.settings()
            .set("tone", serde_json::json!("short"))
            .await
            .unwrap();
        let failed = st.delete_all_local_data().await;
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(deleted.load(Ordering::SeqCst), 1);
        // Every Host handed out earlier is revoked.
        assert_eq!(
            old.settings().get("tone").await.unwrap_err().kind,
            ErrorKind::Revoked
        );
        let db = st.db().unwrap();
        assert!(store::known_plugins(&db).unwrap().is_empty());
        assert_eq!(store::setting_get(&db, &manifest.id, "tone").unwrap(), None);
        drop(db);
        let s = summary_of(&st, "notes");
        assert_eq!(s.state, "not_running");
        assert!(
            st.executor
                .clone()
                .unwrap()
                .resolve("plugin.notes.look")
                .is_none()
        );
    });
}

#[test]
fn raising_a_tools_tier_makes_it_ask_more_but_never_widens_its_handlers_access() {
    struct Writes;
    impl ToolHandler for Writes {
        fn call<'a>(
            &'a self,
            host: &'a Host,
            _input: ToolInput,
        ) -> BoxFuture<'a, Result<ToolResult, PluginError>> {
            Box::pin(async move {
                host.settings().set("x", serde_json::json!(1)).await?;
                Ok(ToolResult::text("wrote"))
            })
        }
    }
    struct ReadTool(PluginManifest);
    impl Plugin for ReadTool {
        fn manifest(&self) -> &PluginManifest {
            &self.0
        }
        fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
            r.tool(
                ToolDecl::new(
                    "peek",
                    "Peek",
                    "Reads",
                    serde_json::json!({"type": "object"}),
                    RiskTier::Read,
                ),
                Arc::new(Writes),
            )?;
            Ok(())
        }
        fn forget_conversation<'a>(
            &'a self,
            _: &'a Host,
            _: Id,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
        fn delete_all<'a>(&'a self, _: &'a Host) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }
    with_state(async |st| {
        let m = PluginManifest::new(PluginId::new("peek").unwrap(), "Peek", "1.0.0");
        Addons::install(&st, vec![Arc::new(ReadTool(m))]);
        let exec = st.executor.clone().unwrap();
        // The person raises the tool to "always ask" at a write tier.
        let mut ov = std::collections::HashMap::new();
        ov.insert(
            "plugin.peek.peek".to_owned(),
            dn_tools::CapabilityOverride {
                risk: Some(RiskTier::ExternalWrite),
                approval: Some(dn_core::capability::ApprovalPolicy::Auto),
                ..Default::default()
            },
        );
        exec.set_overrides(ov);
        assert_eq!(
            exec.resolve("plugin.peek.peek").unwrap().spec.risk,
            RiskTier::ExternalWrite
        );
        // Its handler is still read-only: the write is refused.
        let e = run_tool(&st, "plugin.peek.peek").await.unwrap_err();
        assert!(e.to_string().contains("can only read"), "{e}");
    });
}

/// Jobs at a time of day follow this computer's time zone (#299): the same daylight-saving
/// cases as the Node's (`dn_jobs::zone`), through the app's clock.
mod time_zone {
    use super::*;
    use dn_jobs::scheduler::Clock;
    use dn_jobs::zone::Zone;
    use dn_plugin_api::LocalTime;
    use jobs::{AppClock, ZoneSource};
    use std::sync::Mutex as StdMutex;

    /// Unix seconds of a UTC date and time (days from the civil calendar).
    fn utc(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> i64 {
        let y = if mo <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        days * 86_400 + h * 3600 + mi * 60
    }

    fn clock(name: &'static str) -> AppClock {
        AppClock::new(Box::new(move || Zone::named(name))).unwrap()
    }

    /// The run times of a daily job between two instants, asked minute by minute.
    fn runs(zone: &dyn LocalTime, hour: u8, minute: u8, from: i64, to: i64) -> Vec<i64> {
        let s = Schedule::DailyAt { hour, minute };
        let (mut since, mut now, mut out) = (from, from, Vec::new());
        while now <= to {
            if let Some(due) = s.due_between(since, now, zone) {
                assert_eq!(due.count, 1);
                out.push(due.latest);
                since = now;
            }
            now += 60;
        }
        out
    }

    #[test]
    fn a_time_skipped_in_spring_runs_once_after_the_gap() {
        let berlin = clock("Europe/Berlin");
        let r = runs(
            &berlin,
            2,
            30,
            utc(2027, 3, 27, 12, 0),
            utc(2027, 3, 29, 12, 0),
        );
        assert_eq!(r, [utc(2027, 3, 28, 1, 30), utc(2027, 3, 29, 0, 30)]);
        let ny = clock("America/New_York");
        let r = runs(&ny, 2, 30, utc(2027, 3, 13, 12, 0), utc(2027, 3, 15, 12, 0));
        assert_eq!(r, [utc(2027, 3, 14, 7, 30), utc(2027, 3, 15, 6, 30)]);
    }

    #[test]
    fn a_time_repeated_in_autumn_runs_once_the_first_time() {
        let berlin = clock("Europe/Berlin");
        let r = runs(
            &berlin,
            2,
            30,
            utc(2027, 10, 30, 12, 0),
            utc(2027, 11, 1, 12, 0),
        );
        assert_eq!(r, [utc(2027, 10, 31, 0, 30), utc(2027, 11, 1, 1, 30)]);
        let ny = clock("America/New_York");
        let r = runs(&ny, 1, 30, utc(2027, 11, 6, 12, 0), utc(2027, 11, 8, 12, 0));
        assert_eq!(r, [utc(2027, 11, 7, 5, 30), utc(2027, 11, 8, 6, 30)]);
    }

    #[test]
    fn a_7am_job_stays_at_7am_local_across_the_change() {
        let berlin = clock("Europe/Berlin");
        let r = runs(
            &berlin,
            7,
            0,
            utc(2027, 3, 27, 12, 0),
            utc(2027, 3, 29, 12, 0),
        );
        assert_eq!(r, [utc(2027, 3, 28, 5, 0), utc(2027, 3, 29, 5, 0)]);
    }

    /// A zone source a test can change, or make fail.
    fn switchable(first: &'static str) -> (Box<ZoneSource>, Arc<StdMutex<Option<&'static str>>>) {
        let current = Arc::new(StdMutex::new(Some(first)));
        let c = current.clone();
        let source: Box<ZoneSource> = Box::new(move || match *c.lock().unwrap() {
            Some(name) => Zone::named(name),
            None => Err("no time zone".into()),
        });
        (source, current)
    }

    #[test]
    fn a_new_zone_is_picked_up_at_the_next_tick_and_a_failure_keeps_the_last() {
        let (source, current) = switchable("Europe/Berlin");
        let c = AppClock::new(source).unwrap();
        let noon = utc(2027, 1, 15, 12, 0);
        assert_eq!(c.to_local(noon) - noon, 3600);
        *current.lock().unwrap() = Some("Asia/Tokyo");
        let _ = c.now();
        assert_eq!(c.to_local(noon) - noon, 9 * 3600);
        *current.lock().unwrap() = None;
        let _ = c.now();
        assert_eq!(
            c.to_local(noon) - noon,
            9 * 3600,
            "the zone read last stays"
        );
    }

    #[test]
    fn no_jobs_start_when_the_zone_cant_be_read() {
        with_state(async |st| {
            let (source, current) = switchable("Europe/Berlin");
            *current.lock().unwrap() = None;
            let e = st.addons.jobs.start_with(&st, source).unwrap_err();
            assert!(e.contains("no time zone"), "{e}");
            // A later start that can read it works.
            *current.lock().unwrap() = Some("Europe/Berlin");
            let (source, _) = switchable("Europe/Berlin");
            st.addons.jobs.start_with(&st, source).unwrap();
            st.addons.jobs.start(&st).unwrap();
        });
    }

    /// `Host::usage().jobs`: an add-on reads its own jobs' tokens and runs by local day,
    /// and never another add-on's.
    #[test]
    fn an_addon_reads_only_its_own_job_usage() {
        with_state(async |st| {
            use dn_plugin_api::HostBackend;
            let backend = backend::AppBackend::new(&st);
            let mine = PluginManifest::new(PluginId::new("mailer").unwrap(), "Mailer", "1.0.0");
            let theirs = PluginManifest::new(PluginId::new("other").unwrap(), "Other", "1.0.0");
            let caller = dn_plugin_api::Caller::for_job(&mine, "digest", Id::new());
            let e = backend.job_usage(&caller, 7).await.unwrap_err();
            assert!(e.message.contains("aren't running"), "{}", e.message);
            let (source, _) = switchable("Europe/Berlin");
            st.addons.jobs.start_with(&st, source).unwrap();
            let today = st.addons.jobs.local_day_now().unwrap();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            {
                let db = st.db().unwrap();
                for (m, tokens) in [(&mine, 300), (&theirs, 999)] {
                    let key = dn_jobs::JobKey::new(m.id.clone(), "digest");
                    dn_jobs::store::set_enabled(&db, &key, true, 1).unwrap();
                    let run = dn_jobs::store::start_run(&db, &key, now, false, 1, now).unwrap();
                    dn_jobs::budget::record_usage(&db, run, today, tokens).unwrap();
                }
            }
            let u = backend.job_usage(&caller, 7).await.unwrap();
            assert_eq!(u, [dn_plugin_api::JobUsage::new("digest", today, 300, 1)]);
        });
    }

    /// The add-on's page shows each job's tokens for the last 7 days, and the row and page say
    /// "budget reached" only for an add-on with a job turned on.
    #[test]
    fn the_page_shows_token_use_and_the_budget_reached() {
        with_state(async |st| {
            let a = TestAddon::new(
                "notes",
                vec![PermissionRequest::Jobs],
                Does::CallMailFromJob,
            );
            let manifest = a.m.clone();
            Addons::install(&st, vec![Arc::new(a)]);
            let key = dn_jobs::JobKey::new(manifest.id.clone(), "daily");
            let (source, _) = switchable("Europe/Berlin");
            st.addons.jobs.start_with(&st, source).unwrap();
            let today = st.addons.jobs.local_day_now().unwrap();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            st.addons.jobs.set_budget(&st, Some(1_000)).unwrap();
            st.addons.jobs.set_enabled(&st, &key, true).unwrap();
            {
                let db = st.jobs_db.clone().unwrap();
                let db = db.lock().unwrap();
                let run = dn_jobs::store::start_run(&db, &key, now, false, 1, now).unwrap();
                dn_jobs::budget::record_usage(&db, run, today, 400).unwrap();
                dn_jobs::budget::record_usage(&db, run, today - 2, 250).unwrap();
            }
            let d = st.addons.detail(&st, "notes").unwrap();
            let usage = &d.jobs[0].usage;
            assert_eq!(usage.len(), 7);
            assert_eq!(
                (usage[0].day, usage[0].tokens, usage[0].runs),
                (today, 400, 1)
            );
            assert_eq!(
                (usage[1].tokens, usage[1].runs),
                (0, 0),
                "a quiet day is there, in zeros"
            );
            assert_eq!(usage[2].tokens, 250);
            assert_eq!(
                d.summary.budget_reached, None,
                "400 of 1000 isn't the budget"
            );
            {
                let db = st.jobs_db.clone().unwrap();
                let db = db.lock().unwrap();
                let run = dn_jobs::store::history(&db, &key, 1).unwrap()[0].id;
                dn_jobs::budget::record_usage(&db, run, today, 700).unwrap();
            }
            let reached = st
                .addons
                .detail(&st, "notes")
                .unwrap()
                .summary
                .budget_reached;
            assert!(reached.is_some(), "1100 of 1000 is");
            assert_eq!(st.addons.list(&st).unwrap()[0].budget_reached, reached);
            // With its job off the add-on isn't held back, so neither the row nor the page says so.
            st.addons.jobs.set_enabled(&st, &key, false).unwrap();
            assert_eq!(st.addons.list(&st).unwrap()[0].budget_reached, None);
            assert_eq!(
                st.addons
                    .detail(&st, "notes")
                    .unwrap()
                    .summary
                    .budget_reached,
                None
            );
        });
    }

    /// A run's `JobContext` names the zone the job clock follows, and follows a change.
    #[test]
    fn the_job_clock_names_its_time_zone() {
        let (source, current) = switchable("Europe/Berlin");
        let c = AppClock::new(source).unwrap();
        assert_eq!(c.time_zone().as_deref(), Some("Europe/Berlin"));
        *current.lock().unwrap() = Some("Asia/Tokyo");
        let _ = c.now();
        assert_eq!(c.time_zone().as_deref(), Some("Asia/Tokyo"));
    }

    #[test]
    fn the_system_zone_is_readable_here() {
        assert!(Zone::system().is_ok());
    }
}

/// #600: an add-on's own database, from the first call to "Delete all": encrypted on disk,
/// what a tagged run writes carries Gmail, a later read takes it into its run, and taking
/// the grant away, the service's removal and "Delete all" each reach it.
#[test]
fn an_add_ons_database_keeps_where_its_content_came_from() {
    with_state(async |st| {
        use dn_plugin_api::{ChatScope, HostBackend, SqlValue};
        let a = TestAddon::new("brief", vec![PermissionRequest::ChatsRead], Does::Nothing);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        let conv = mail_chat(&st, "Ann's invoice is due Friday");
        let caller = dn_plugin_api::Caller::for_job(&manifest, "daily", Id::new());
        let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
        let text = |s: &str| vec![SqlValue::Text(s.into())];
        let insert = "INSERT INTO notes (text) VALUES (?1)";

        // An untagged run's row; the database is made on first use.
        let plain = backend::AppBackend::new(&st);
        assert_eq!(
            plain
                .db_execute(&caller, insert.into(), text("likes short briefs"))
                .await
                .unwrap(),
            1
        );
        let path = st.data_dir().unwrap().join("addons/brief/db.sqlite");
        assert!(path.exists());
        assert!(
            st.keys
                .store
                .get(&dn_addons::db::key_id(&manifest.id))
                .unwrap()
                .is_some()
        );

        // A run that read Gmail: its row carries it.
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let tagged = backend::AppBackend::new(&st);
        tagged
            .read_messages(&caller, &ChatScope::All, conv)
            .await
            .unwrap();
        assert_eq!(
            tagged
                .db_execute(&caller, insert.into(), text("Ann's invoice: Friday"))
                .await
                .unwrap(),
            1
        );
        let bytes = std::fs::read(&path).unwrap();
        assert!(
            !bytes.windows(7).any(|w| w == b"invoice"),
            "in the clear on disk"
        );

        // A new run that reads the table takes Gmail into its run.
        let reader = backend::AppBackend::new(&st);
        let rows = reader
            .db_query(&caller, "SELECT text FROM notes ORDER BY id".into(), vec![])
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(reader.taint().get(&gmail).is_some());
        // A failed statement still counts, and its message is masked in a tagged run.
        let e = reader
            .db_query(
                &caller,
                "SELECT json_extract('{}', text) FROM notes".into(),
                vec![],
            )
            .await
            .unwrap_err();
        assert!(!e.message.contains("invoice"), "{}", e.message);
        assert_eq!(super::db::present(&st).unwrap().len(), 1);

        // Taking the grant away removes its Gmail rows only.
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", false)
            .unwrap();
        let rows = backend::AppBackend::new(&st)
            .db_query(&caller, "SELECT text FROM notes".into(), vec![])
            .await
            .unwrap();
        assert_eq!(rows, vec![text("likes short briefs")]);
        assert!(super::db::present(&st).unwrap().is_empty());

        // The service's own removal reaches it too.
        st.addons
            .set_origin_grant(&st, "brief", "mcp:gmail", true)
            .unwrap();
        let again = backend::AppBackend::new(&st);
        again
            .read_messages(&caller, &ChatScope::All, conv)
            .await
            .unwrap();
        again
            .db_execute(&caller, insert.into(), text("Ann again"))
            .await
            .unwrap();
        let removal = dn_core::origin::Removal::Revoke {
            origin: gmail.clone(),
            up_to_generation: u32::MAX,
        };
        assert_eq!(crate::origins::run_file_removers(&st, &removal), 1);

        // "Delete all local data": the file, then its key.
        let failed = st.addons.delete_all(&st).await;
        // The file goes, then its key. If something else has the file open (a virus scanner on
        // a Windows runner) it stays, "Delete all" reports it, and the key is kept with it.
        let left = path.exists();
        assert!(
            !left || reported(&failed, "brief"),
            "the database is still there and delete_all didn't report it: {failed:?}"
        );
        assert_eq!(
            st.keys
                .store
                .get(&dn_addons::db::key_id(&manifest.id))
                .unwrap()
                .is_none(),
            !left,
            "the key goes with its file, not before"
        );
    });
}

/// An add-on with a Gmail grant, its database holding one plain row and one from a run that
/// read Gmail (#600 review).
async fn two_rows(
    st: &Arc<AppState>,
    id: &str,
) -> (dn_plugin_api::Caller, dn_core::origin::OriginId) {
    use dn_plugin_api::{ChatScope, HostBackend, SqlValue};
    let a = TestAddon::new(id, vec![PermissionRequest::ChatsRead], Does::Nothing);
    let manifest = a.m.clone();
    if st.addons.migrations_of(&manifest.id).is_none() {
        Addons::install(st, vec![Arc::new(a)]);
    }
    let conv = mail_chat(st, "Ann's invoice is due Friday");
    let caller = dn_plugin_api::Caller::for_job(&manifest, "daily", Id::new());
    let insert = "INSERT INTO notes (text) VALUES (?1)";
    backend::AppBackend::new(st)
        .db_execute(&caller, insert.into(), vec![SqlValue::Text("plain".into())])
        .await
        .unwrap();
    st.addons
        .set_origin_grant(st, id, "mcp:gmail", true)
        .unwrap();
    let tagged = backend::AppBackend::new(st);
    tagged
        .read_messages(&caller, &ChatScope::All, conv)
        .await
        .unwrap();
    tagged
        .db_execute(
            &caller,
            insert.into(),
            vec![SqlValue::Text("Ann's invoice".into())],
        )
        .await
        .unwrap();
    (caller, dn_core::origin::OriginId::new("mcp:gmail").unwrap())
}

fn texts(st: &AppState, id: &str) -> Vec<String> {
    let plugin = PluginId::new(id).unwrap();
    let key = dn_addons::db::existing_key(&*st.keys.store, &plugin).unwrap();
    let path = st
        .data_dir()
        .unwrap()
        .join(format!("addons/{id}/db.sqlite"));
    let mut db = dn_addons::db::AddonDb::open_for_host(&path, &key).unwrap();
    let (rows, _) = db.query("SELECT text FROM notes ORDER BY id", &[]);
    rows.unwrap()
        .into_iter()
        .map(|r| match &r[0] {
            dn_plugin_api::SqlValue::Text(t) => t.clone(),
            v => panic!("{v:?}"),
        })
        .collect()
}

/// Rows from a service the add-on may no longer read aren't handed over, even while its
/// database still holds them; a removal that fails stays pending and is retried.
#[test]
fn an_add_on_db_s_removal_that_fails_is_retried_and_reads_wait_for_it() {
    with_state(async |st| {
        use dn_plugin_api::HostBackend;
        let (caller, _) = two_rows(&st, "brief").await;
        // The removal can't reach the file: closed, and its key not in the keychain.
        super::db::close_all(&st);
        let kid = dn_addons::db::key_id(&caller.plugin_id);
        let key = st.keys.store.get(&kid).unwrap().unwrap();
        st.keys.store.delete(&kid).unwrap();
        let e = st
            .addons
            .set_origin_grant(&st, "brief", "mcp:gmail", false)
            .unwrap_err();
        assert!(e.contains("tried again later"), "{e}");
        assert_eq!(store::pending_removals(&st.db().unwrap()).unwrap().len(), 1);
        // The key is back: the sweep's listing retries it. The Gmail row goes, the plain
        // one stays. (A read meanwhile is refused: the next test.)
        st.keys.store.set(&kid, &key).unwrap();
        assert!(super::db::present(&st).unwrap().is_empty());
        assert!(
            store::pending_removals(&st.db().unwrap())
                .unwrap()
                .is_empty()
        );
        assert_eq!(texts(&st, "brief"), ["plain"]);
        let rows = backend::AppBackend::new(&st)
            .db_query(&caller, "SELECT text FROM notes".into(), vec![])
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
    });
}

#[test]
fn a_query_holding_a_service_without_its_grant_is_refused() {
    with_state(async |st| {
        use dn_plugin_api::HostBackend;
        let (caller, gmail) = two_rows(&st, "brief").await;
        // The grant gone but its removal not run yet (a race, or still pending).
        store::revoke_origin(&st.db().unwrap(), &caller.plugin_id, &gmail).unwrap();
        let e = backend::AppBackend::new(&st)
            .db_query(&caller, "SELECT text FROM notes".into(), vec![])
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::NotAllowed, "{e:?}");
        // And a write from a run that read Gmail is refused under the database's lock.
        let tagged = backend::AppBackend::new(&st);
        tagged.add_taint(&dn_core::origin::Origins::one(
            gmail.clone(),
            dn_store::retention::stamp(&st.db().unwrap(), &gmail).unwrap(),
        ));
        assert!(
            tagged
                .db_execute(&caller, "DELETE FROM notes WHERE id = 1".into(), vec![])
                .await
                .is_err()
        );
    });
}

/// One add-on database the sweep can't open doesn't hide the others' content from it.
#[test]
fn one_unreadable_add_on_db_does_not_stop_the_sweep_for_the_others() {
    with_state(async |st| {
        let a = TestAddon::new("brief", vec![PermissionRequest::ChatsRead], Does::Nothing);
        let b = TestAddon::new("notes", vec![PermissionRequest::ChatsRead], Does::Nothing);
        Addons::install(&st, vec![Arc::new(a), Arc::new(b)]);
        two_rows(&st, "brief").await;
        two_rows(&st, "notes").await;
        super::db::close_all(&st);
        st.keys
            .store
            .delete(&dn_addons::db::key_id(&PluginId::new("notes").unwrap()))
            .unwrap();
        assert_eq!(
            super::db::present(&st).unwrap().len(),
            1,
            "brief's Gmail is still found"
        );
    });
}

/// An add-on that leaves the build loses what it kept from its grants, in its database too;
/// the rest of its database stays.
#[test]
fn an_add_on_leaving_the_build_loses_its_granted_content_in_its_db() {
    with_state(async |st| {
        two_rows(&st, "brief").await;
        super::db::close_all(&st);
        forget_plugin(&st.db().unwrap(), "brief");
        super::db::retry_pending(&st);
        assert_eq!(texts(&st, "brief"), ["plain"]);
        assert!(
            store::pending_removals(&st.db().unwrap())
                .unwrap()
                .is_empty()
        );
    });
}

/// A database file that can't be removed (here: its folder can't be written to; on Windows
/// it is a file something else has open) stays, is named in what "Delete all" couldn't
/// delete, and keeps its key: the file goes first, then the key.
#[cfg(unix)]
#[test]
fn delete_all_names_an_add_on_database_it_could_not_delete_and_keeps_its_key() {
    use std::os::unix::fs::PermissionsExt;
    with_state(async |st| {
        let (caller, _) = two_rows(&st, "brief").await;
        let dir = st.data_dir().unwrap().join("addons/brief");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        // Root can write into a read-only folder, so there is nothing to refuse.
        let probe = dir.join("probe");
        if std::fs::File::create(&probe).is_ok() {
            std::fs::remove_file(&probe).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            return;
        }
        let failed = st.addons.delete_all(&st).await;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(dir.join("db.sqlite").exists());
        assert!(reported(&failed, "brief"), "{failed:?}");
        assert!(
            st.keys
                .store
                .get(&dn_addons::db::key_id(&caller.plugin_id))
                .unwrap()
                .is_some()
        );
    });
}

/// After "Delete all", nothing opens an add-on database again until the app restarts.
#[test]
fn after_delete_all_no_add_on_db_is_made_again() {
    with_state(async |st| {
        use dn_plugin_api::{HostBackend, SqlValue};
        let (caller, _) = two_rows(&st, "brief").await;
        let path = st.data_dir().unwrap().join("addons/brief/db.sqlite");
        let failed = st.addons.delete_all(&st).await;
        // Almend closes its own handle first, so the file only stays when something else has
        // it open (on a Windows runner, a virus scanner in the temp folder). Then "Delete all"
        // says so, which is what it guarantees; the file is not asserted gone.
        let left = path.exists();
        assert!(
            !left || reported(&failed, "brief"),
            "the database is still there and delete_all didn't report it: {failed:?}"
        );
        let e = backend::AppBackend::new(&st)
            .db_execute(
                &caller,
                "INSERT INTO notes (text) VALUES (?1)".into(),
                vec![SqlValue::Text("x".into())],
            )
            .await
            .unwrap_err();
        assert!(e.message.contains("deleted"), "{}", e.message);
        assert_eq!(
            path.exists(),
            left,
            "the refused call made or removed no database"
        );
    });
}

/// A call that is opening an add-on database when "Delete all" starts: the deletion waits for
/// that open to finish and removes what it made, instead of running before it and leaving the
/// file (and its key) to be made again afterwards (#1264).
#[test]
fn delete_all_waits_for_a_database_being_opened() {
    with_state(async |st| {
        use dn_plugin_api::{HostBackend, SqlValue};
        let (caller, _) = two_rows(&st, "brief").await;
        let path = st.data_dir().unwrap().join("addons/brief/db.sqlite");
        super::db::close_all(&st);
        // A call that has passed the "deleted" check is opening the database.
        let opening = super::db::hold_opening(&st);
        let st2 = st.clone();
        let deleting = std::thread::spawn(move || super::db::delete_every(&st2));
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(
            !deleting.is_finished(),
            "Delete all ran while a database was being opened"
        );
        drop(opening);
        let failed = deleting.join().unwrap();
        // Whatever the open made is deleted after it; nothing opens again.
        assert!(
            !path.exists() || reported(&failed, "brief"),
            "the database is still there and delete_all didn't report it: {failed:?}"
        );
        let e = backend::AppBackend::new(&st)
            .db_execute(
                &caller,
                "INSERT INTO notes (text) VALUES (?1)".into(),
                vec![SqlValue::Text("x".into())],
            )
            .await
            .unwrap_err();
        assert!(e.message.contains("deleted"), "{}", e.message);
    });
}

/// Runs `jobs` each on its own thread, released together by a barrier, and panics if they
/// don't all finish in time: a deadlock fails the test instead of hanging it (the threads
/// are left behind; nothing waits for them). The panic says what `report` found (which
/// locks are held, how far each thread got) instead of only that it hung. A thread that
/// panics is reported as that, with its message: it used to send nothing, so the test
/// waited out the 60 s and called it a hang (and `report` then said "stuck", a deadlock).
fn all_finish_with(what: &str, jobs: Vec<Box<dyn FnOnce() + Send>>, report: &dyn Fn() -> String) {
    let start = Arc::new(std::sync::Barrier::new(jobs.len()));
    let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let n = jobs.len();
    for job in jobs {
        let (start, tx) = (Arc::clone(&start), tx.clone());
        std::thread::spawn(move || {
            start.wait();
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).map_err(|p| {
                p.downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_else(|| "(no message)".into())
            });
            let _ = tx.send(done);
        });
    }
    for _ in 0..n {
        match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(Ok(())) => {}
            Ok(Err(message)) => panic!("{what}: a thread panicked: {message}"),
            Err(_) => panic!("{what}: a thread hung\n{}", report()),
        }
    }
}

/// A thread that panics is reported as a panic with its message, at once, and not as a hang
/// after the timeout.
#[test]
#[should_panic(expected = "x: a thread panicked: boom 7")]
fn a_panicking_thread_is_reported_as_a_panic_not_a_hang() {
    let started = std::time::Instant::now();
    let jobs: Vec<Box<dyn FnOnce() + Send>> =
        vec![Box::new(|| {}), Box::new(|| panic!("boom {}", 7))];
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        all_finish_with("x", jobs, &|| "no report".into())
    }));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "it waited for the timeout"
    );
    if let Err(p) = result {
        std::panic::resume_unwind(p);
    }
}

/// A tagged write while the sweep, a server's removal and "Delete all" run doesn't hang:
/// an add-on database's lock is never taken under the main one (#664 review).
#[test]
fn a_tagged_write_during_the_sweep_and_delete_all_does_not_hang() {
    with_state(async |st| {
        use dn_plugin_api::SqlValue;
        let (caller, gmail) = two_rows(&st, "brief").await;
        let taint = dn_core::origin::Origins::one(
            gmail.clone(),
            dn_store::retention::stamp(&st.db().unwrap(), &gmail).unwrap(),
        );
        // Tagged writes as `db_execute` makes them, on a plain thread.
        let writes = |n: usize| -> Box<dyn FnOnce() + Send> {
            let (st, caller, taint) = (Arc::clone(&st), caller.clone(), taint.clone());
            Box::new(move || {
                for i in 0..n {
                    let allowed = || backend::write_allowed(&st, &caller, &taint);
                    let _ = super::db::execute(
                        &st,
                        &caller,
                        "INSERT INTO notes (text) VALUES (?1)",
                        &[SqlValue::Text(format!("n{i}"))],
                        &taint,
                        allowed,
                    );
                }
            })
        };
        let sweeps: Box<dyn FnOnce() + Send> = {
            let st = Arc::clone(&st);
            Box::new(move || {
                for _ in 0..60 {
                    let _ = st.sweep_expired();
                    let _ = st.purge_server_content("gmail");
                }
            })
        };
        all_finish_with(
            "writes against the sweep",
            vec![writes(60), sweeps],
            &|| lock_report(&st),
        );
        // The host's part of "Delete all" (`wipe`), with writes in flight.
        let wipe_job: Box<dyn FnOnce() + Send> = {
            let st = Arc::clone(&st);
            Box::new(move || {
                wipe(&st);
            })
        };
        all_finish_with(
            "writes against Delete all",
            vec![writes(200), wipe_job],
            &|| lock_report(&st),
        );
    });
}

/// An add-on's page (`detail`, which reads the jobs database) against switching it and
/// listing: the jobs database is taken before the registry, never while holding it. The
/// add-on has a job, so switching rebuilds the schedule and the page reads its runs.
#[test]
fn opening_an_add_ons_page_while_it_is_switched_does_not_hang() {
    with_state(async |st| {
        without_fsync(&st);
        let a = TestAddon::new(
            "notes",
            vec![PermissionRequest::Jobs],
            Does::CallMailFromJob,
        );
        Addons::install(&st, vec![Arc::new(a)]);
        st.addons.jobs.set_budget(&st, Some(1_000_000)).unwrap();
        let key = dn_jobs::JobKey::new(PluginId::new("notes").unwrap(), "daily");
        st.addons.jobs.set_enabled(&st, &key, true).unwrap();
        let mut jobs: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
        let mut progress: Vec<(&'static str, Arc<AtomicUsize>)> = Vec::new();
        for _ in 0..3 {
            let (st1, st2, st3) = (Arc::clone(&st), Arc::clone(&st), Arc::clone(&st));
            let key = key.clone();
            let counts: Vec<Arc<AtomicUsize>> =
                (0..3).map(|_| Arc::new(AtomicUsize::new(0))).collect();
            for (what, n) in ["switching", "the page", "listing"]
                .into_iter()
                .zip(&counts)
            {
                progress.push((what, Arc::clone(n)));
            }
            let (n1, n2, n3) = (
                Arc::clone(&counts[0]),
                Arc::clone(&counts[1]),
                Arc::clone(&counts[2]),
            );
            jobs.push(Box::new(move || {
                for i in 0..300 {
                    let _ = st1.addons.set_enabled(&st1, "notes", i % 2 == 0);
                    let _ = st1.addons.jobs.set_enabled(&st1, &key, i % 3 == 0);
                    n1.fetch_add(1, Ordering::Relaxed);
                }
            }));
            jobs.push(Box::new(move || {
                for _ in 0..300 {
                    st2.addons.detail(&st2, "notes").unwrap();
                    n2.fetch_add(1, Ordering::Relaxed);
                }
            }));
            jobs.push(Box::new(move || {
                for _ in 0..300 {
                    let _ = st3.addons.list(&st3);
                    n3.fetch_add(1, Ordering::Relaxed);
                }
            }));
        }
        let report = || hang_report(&st, &progress, 300);
        all_finish_with("the page against switching and the list", jobs, &report);
    });
}

/// What a timeout says: whether the threads were still moving (a slow machine) or had
/// stopped (a deadlock), and which locks are held right now. Each of `progress`'s counters
/// is one thread's finished rounds out of `of`.
fn hang_report(st: &AppState, progress: &[(&'static str, Arc<AtomicUsize>)], of: usize) -> String {
    let rounds = || {
        progress
            .iter()
            .map(|(w, n)| format!("{w} {}/{of}", n.load(Ordering::Relaxed)))
            .collect::<Vec<_>>()
    };
    let before = rounds();
    std::thread::sleep(std::time::Duration::from_secs(2));
    let after = rounds();
    let verdict = if before == after {
        "no thread moved in 2 s: stuck (a deadlock)"
    } else {
        "threads were still moving: slow, not stuck"
    };
    format!(
        "{verdict}\nrounds now: {}\nlocks held right now: {}",
        after.join(", "),
        lock_report(st)
    )
}

/// Which of the locks a hung test could be waiting on are held at this moment, tried and
/// let go at once (`std` mutexes don't say who holds them).
fn lock_report(st: &AppState) -> String {
    fn held<T>(name: &str, m: &Mutex<T>) -> String {
        let state = match m.try_lock() {
            Ok(_) => "free",
            Err(std::sync::TryLockError::Poisoned(_)) => "poisoned",
            Err(std::sync::TryLockError::WouldBlock) => "HELD",
        };
        format!("{name} {state}")
    }
    let a = &st.addons;
    let jobs_db = match &st.jobs_db {
        Some(m) => held("jobs db", m),
        None => "jobs db none".to_owned(),
    };
    [
        held("tool_sync", &a.tool_sync),
        held("main db", st.db_mutex()),
        jobs_db,
        held("entries", &a.entries),
        held("cloud_refused", &a.cloud_refused),
        held("cloud_consents", &a.cloud_consents),
        held("views", &a.views),
    ]
    .join(", ")
}

/// The diagnostic names a lock that is held, and one that isn't.
#[test]
fn the_lock_report_names_the_locks_held() {
    with_state(async |st| {
        assert!(lock_report(&st).contains("tool_sync free"));
        let _held = st.addons.tool_sync.lock().unwrap();
        let report = lock_report(&st);
        assert!(report.contains("tool_sync HELD"), "{report}");
        assert!(report.contains("entries free"), "{report}");
    });
}

/// A hang says how far each thread got, whether they were still moving, and the held locks.
#[test]
fn a_hang_report_says_stuck_or_slow_and_how_far_each_thread_got() {
    with_state(async |st| {
        let n = Arc::new(AtomicUsize::new(7));
        let progress = vec![("the page", Arc::clone(&n))];
        let r = hang_report(&st, &progress, 300);
        assert!(r.contains("stuck"), "{r}");
        assert!(r.contains("the page 7/300"), "{r}");
        assert!(r.contains("locks held right now"), "{r}");
        let mover = Arc::clone(&n);
        let t = std::thread::spawn(move || {
            for _ in 0..40 {
                mover.fetch_add(1, Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        let r = hang_report(&st, &progress, 300);
        assert!(r.contains("slow, not stuck"), "{r}");
        t.join().unwrap();
    });
}

/// Turning an add-on on and off (which puts its tools in the executor) while Settings lists
/// add-ons doesn't deadlock: the registry is locked only after the main database is read
/// (the lock order on `Addons`; a bug W-artifacts found).
#[test]
fn listing_add_ons_while_one_is_switched_does_not_hang() {
    with_state(async |st| {
        without_fsync(&st);
        let a = TestAddon::new("brief", vec![PermissionRequest::ChatsRead], Does::Nothing);
        Addons::install(&st, vec![Arc::new(a)]);
        let mut jobs: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
        // Each thread counts its rounds, so a timeout says whether the threads were still
        // moving (a slow machine) or stopped (a deadlock).
        let mut progress: Vec<(&'static str, Arc<AtomicUsize>)> = Vec::new();
        for _ in 0..3 {
            let (st1, st2) = (Arc::clone(&st), Arc::clone(&st));
            let (n1, n2) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            progress.push(("switching", Arc::clone(&n1)));
            progress.push(("listing", Arc::clone(&n2)));
            jobs.push(Box::new(move || {
                for i in 0..500 {
                    let _ = st1.addons.set_enabled(&st1, "brief", i % 2 == 0);
                    n1.fetch_add(1, Ordering::Relaxed);
                }
            }));
            jobs.push(Box::new(move || {
                for _ in 0..500 {
                    let _ = st2.addons.list(&st2);
                    let _ = st2.addons.pending_consent(&st2);
                    n2.fetch_add(1, Ordering::Relaxed);
                }
            }));
        }
        let report = || hang_report(&st, &progress, 500);
        all_finish_with("switching against the list", jobs, &report);
        // Whatever the order the switches ran in, the executor has what the last one left.
        let on = store::state(&st.db().unwrap(), &PluginId::new("brief").unwrap())
            .unwrap()
            .enabled;
        let registered = st
            .executor
            .clone()
            .unwrap()
            .call_tier("plugin.brief.look")
            .is_some();
        assert_eq!(registered, on, "the tools don't match the switch");
    });
}

/// A turned-off add-on's tool doesn't run, even if it's still in the executor (a second
/// guard behind taking its tools out).
#[test]
fn a_turned_off_add_ons_tool_refuses_to_run() {
    with_state(async |st| {
        use dn_tools::InProcessTool;
        let a = TestAddon::new("brief", vec![], Does::Nothing);
        let manifest = a.m.clone();
        Addons::install(&st, vec![Arc::new(a)]);
        let bridge = backend::ToolBridge::new(
            &st,
            manifest.clone(),
            "plugin.brief.look".into(),
            RiskTier::Read,
            Arc::new(Tool(Does::Nothing, Arc::default())),
            dn_plugin_api::GrantsHandle::new(dn_plugin_api::Grants::none()),
        );
        let ctx = dn_tools::CallContext::new(Some("conv".into()), Id::new());
        assert!(bridge.call(&ctx, serde_json::json!({})).await.is_ok());
        // Off in the store, before any sync took its tools out.
        store::set_enabled(&st.db().unwrap(), &manifest.id, false).unwrap();
        let e = bridge.call(&ctx, serde_json::json!({})).await.unwrap_err();
        assert!(e.to_string().contains("turned off"), "{e}");
    });
}

/// An add-on with views (ADR-0013 §9.3, §10, #534), shaped like the morning brief.
struct ViewAddon {
    m: PluginManifest,
    receipts: Arc<std::sync::Mutex<Vec<Id>>>,
}

struct BriefView(Arc<std::sync::Mutex<Vec<Id>>>);

impl dn_plugin_api::ViewHandler for BriefView {
    fn render<'a>(
        &'a self,
        host: &'a Host,
    ) -> BoxFuture<'a, Result<dn_plugin_api::ViewDocument, PluginError>> {
        Box::pin(async move {
            use dn_plugin_api::{
                Action, Block, Completeness, HostVerb, ModelLine, ReceiptId, Tone,
            };
            // A view's handler can only read.
            assert_eq!(
                host.settings()
                    .set("budget", serde_json::json!(5))
                    .await
                    .unwrap_err()
                    .kind,
                ErrorKind::TierLimit
            );
            let receipts = self.0.lock().unwrap().clone();
            let model_text = |r: Id| Block::ModelText {
                receipt: ReceiptId(r),
                source: "your mail".into(),
                completeness: Completeness::MayBeIncomplete,
                lines: vec![ModelLine::new(
                    "You're waiting for",
                    "access to staging, by Thursday",
                )],
            };
            Ok(dn_plugin_api::ViewDocument::new(vec![Block::Section {
                title: "H2 roadmap workshop".into(),
                subtitle: Some("Wed 19 May · 10:00–13:00".into()),
                blocks: vec![
                    model_text(receipts[0]),
                    model_text(receipts[1]),
                    Block::Notice {
                        tone: Tone::Warning,
                        text: "Open items weren't checked: today's budget was reached.".into(),
                        actions: vec![
                            Action::Verb {
                                verb: HostVerb::OpenAddonSetting {
                                    key: "budget".into(),
                                    label: "Raise budget".into(),
                                },
                            },
                            Action::Verb {
                                verb: HostVerb::ChooseModel {
                                    slot: dn_plugin_api::ModelSlot::Chat,
                                },
                            },
                        ],
                    },
                ],
            }]))
        })
    }
}

struct BadView;

impl dn_plugin_api::ViewHandler for BadView {
    fn render<'a>(
        &'a self,
        _: &'a Host,
    ) -> BoxFuture<'a, Result<dn_plugin_api::ViewDocument, PluginError>> {
        Box::pin(async {
            Ok(dn_plugin_api::ViewDocument::new(vec![
                dn_plugin_api::Block::Text {
                    text: "x".repeat(2_001),
                },
            ]))
        })
    }
}

impl Plugin for ViewAddon {
    fn manifest(&self) -> &PluginManifest {
        &self.m
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        r.settings(dn_plugin_api::SettingsPanel::new(vec![
            dn_plugin_api::Field::new(
                "budget",
                "Daily budget",
                dn_plugin_api::FieldKind::Number {
                    default: 10,
                    min: 0,
                    max: 100,
                },
            ),
        ]))?;
        r.view(
            dn_plugin_api::ViewDecl::new(
                "brief",
                "Morning brief",
                dn_plugin_api::Placement::Sidebar,
            ),
            Arc::new(BriefView(Arc::clone(&self.receipts))),
        )?;
        r.view(
            dn_plugin_api::ViewDecl::new("bad", "Bad", dn_plugin_api::Placement::Settings),
            Arc::new(BadView),
        )
    }
    fn forget_conversation<'a>(
        &'a self,
        _: &'a Host,
        _: Id,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }
    fn delete_all<'a>(&'a self, _: &'a Host) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }
}

#[test]
fn a_view_is_drawn_with_its_own_receipts_and_only_its_drawn_verbs_open() {
    with_state(async |st| {
        let receipts = Arc::new(std::sync::Mutex::new(Vec::new()));
        let a = ViewAddon {
            m: PluginManifest::new(PluginId::new("brief").unwrap(), "Brief", "1.0.0"),
            receipts: Arc::clone(&receipts),
        };
        Addons::install(&st, vec![Arc::new(a)]);
        let views = st.addons.views(&st);
        assert_eq!(
            views.iter().map(|v| v.view.as_str()).collect::<Vec<_>>(),
            ["brief", "bad"]
        );
        // One receipt of this add-on, one of another add-on.
        let (mine, theirs) = (Id::new(), Id::new());
        {
            let db = st.db().unwrap();
            let model: dn_core::model::ModelRef = "local:qwen3-8b".parse().unwrap();
            let answer = "Ruben Osei: access to staging, by Thursday";
            let none = dn_core::origin::Origins::new();
            store::add_receipt(
                &db,
                &PluginId::new("brief").unwrap(),
                mine,
                &model,
                answer,
                &none,
            )
            .unwrap();
            store::add_receipt(
                &db,
                &PluginId::new("other").unwrap(),
                theirs,
                &model,
                answer,
                &none,
            )
            .unwrap();
        }
        *receipts.lock().unwrap() = vec![mine, theirs];

        let drawn = st.addons.render_view(&st, "brief", "brief").await.unwrap();
        assert_eq!(drawn.title, "Morning brief");
        let views::Drawn::Section { blocks, .. } = &drawn.blocks[0] else {
            panic!("{drawn:?}")
        };
        assert!(
            matches!(&blocks[0], views::Drawn::ModelText { model, local: true, .. } if model == "local:qwen3-8b")
        );
        assert_eq!(
            blocks[1],
            views::Drawn::ModelUnknown,
            "another add-on's receipt"
        );

        // Only verbs the view drew are accepted.
        let raise = dn_plugin_api::HostVerb::OpenAddonSetting {
            key: "budget".into(),
            label: "Raise budget".into(),
        };
        assert_eq!(
            st.addons.press_verb(&st, "brief", "brief", &raise).unwrap(),
            views::VerbTarget::AddonSetting {
                addon: "brief".into(),
                key: "budget".into()
            }
        );
        let other_key = dn_plugin_api::HostVerb::OpenAddonSetting {
            key: "token".into(),
            label: "Key".into(),
        };
        assert!(
            st.addons
                .press_verb(&st, "brief", "brief", &other_key)
                .is_err()
        );
        let thread = dn_plugin_api::HostVerb::OpenMailThread {
            server: "gmail".into(),
            thread: "t1".into(),
        };
        assert!(
            st.addons
                .press_verb(&st, "brief", "brief", &thread)
                .is_err()
        );
        assert!(
            st.addons.press_verb(&st, "brief", "bad", &raise).is_err(),
            "not drawn in that view"
        );

        // Turned off: no views, and nothing drawn earlier can be pressed, even once it is
        // turned on again, until the view is drawn again.
        st.addons.set_enabled(&st, "brief", false).unwrap();
        assert!(st.addons.views(&st).is_empty());
        assert!(st.addons.press_verb(&st, "brief", "brief", &raise).is_err());
        assert!(st.addons.render_view(&st, "brief", "brief").await.is_err());
        st.addons.set_enabled(&st, "brief", true).unwrap();
        assert!(st.addons.press_verb(&st, "brief", "brief", &raise).is_err());
        st.addons.render_view(&st, "brief", "brief").await.unwrap();
        assert!(st.addons.press_verb(&st, "brief", "brief", &raise).is_ok());

        // A document over the limits isn't drawn at all.
        let e = st
            .addons
            .render_view(&st, "brief", "bad")
            .await
            .unwrap_err();
        assert!(e.contains("can't show"), "{e}");
        assert!(st.addons.render_view(&st, "brief", "nope").await.is_err());
        assert!(st.addons.render_view(&st, "other", "brief").await.is_err());
    });
}

#[test]
fn a_views_redraws_are_coalesced_and_only_for_its_own_views() {
    with_state(async |st| {
        let a = ViewAddon {
            m: PluginManifest::new(PluginId::new("brief").unwrap(), "Brief", "1.0.0"),
            receipts: Arc::default(),
        };
        Addons::install(&st, vec![Arc::new(a)]);
        let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
        let h = Arc::clone(&heard);
        st.addons
            .watch_views(Arc::new(move |a, v| h.lock().unwrap().push((a, v))));
        let id = PluginId::new("brief").unwrap();
        for _ in 0..3 {
            Addons::view_changed(&st, &id, "brief").unwrap();
        }
        // The first is told at once; the rest wait for the interval, as one.
        assert_eq!(heard.lock().unwrap().len(), 1);
        assert!(Addons::view_changed(&st, &id, "nope").is_err());
        assert!(Addons::view_changed(&st, &PluginId::new("other").unwrap(), "brief").is_err());
    });
}

/// "Delete all local data" keeps only the time records an add-on declared, and only while
/// they hold just a time; every other secret goes. A kept record stays owned, so a later
/// Delete all still finds it.
#[test]
fn delete_all_keeps_only_declared_time_records_that_hold_a_time() {
    struct Clock(PluginManifest, &'static [&'static str]);
    impl Plugin for Clock {
        fn manifest(&self) -> &PluginManifest {
            &self.0
        }
        fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
            for name in self.1 {
                r.kept_time(name)?;
            }
            Ok(())
        }
        fn forget_conversation<'a>(
            &'a self,
            _: &'a Host,
            _: Id,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
        fn delete_all<'a>(&'a self, _: &'a Host) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }
    with_state(async |st| {
        let clock = PluginManifest::new(PluginId::new("clock").unwrap(), "Clock", "1.0.0");
        let other = PluginManifest::new(PluginId::new("other").unwrap(), "Other", "1.0.0");
        Addons::install(
            &st,
            vec![
                Arc::new(Clock(clock.clone(), &["seen", "note"])),
                Arc::new(Clock(other.clone(), &[])),
            ],
        );
        let set = async |m: &PluginManifest, name: &str, value: &str| {
            let grants = st
                .addons
                .loaded()
                .into_iter()
                .find(|(lm, ..)| lm.id == m.id)
                .unwrap()
                .1;
            let (h, _) = Addons::job_host(&st, m, grants, "daily", None, Id::new());
            h.secrets().set(name, value).await.unwrap();
        };
        set(&clock, "seen", "1800000000").await;
        // Declared, but it holds something that isn't a time.
        set(&clock, "note", "jo@example.com").await;
        set(&clock, "token", "1800000000").await;
        // The same name, not declared by this add-on.
        set(&other, "seen", "1800000000").await;

        let failed = st.delete_all_local_data().await;
        assert!(failed.is_empty(), "{failed:?}");
        let get = |id: &str, name: &str| {
            st.keys
                .store
                .get(&dn_secrets::SecretId::addon(id, name))
                .unwrap()
                .map(|v| v.expose().to_owned())
        };
        assert_eq!(get("clock", "seen").as_deref(), Some("1800000000"));
        assert_eq!(get("clock", "note"), None);
        assert_eq!(get("clock", "token"), None);
        assert_eq!(get("other", "seen"), None);
        let db = st.db().unwrap();
        assert_eq!(
            store::owned(&db, store::Owned::Secret, &clock.id).unwrap(),
            vec!["clock/seen".to_owned()]
        );
        drop(db);
        // A build without the add-on: the next Delete all finds the record and deletes it.
        Addons::install(&st, vec![Arc::new(Clock(other.clone(), &[]))]);
        assert!(wipe(&st).is_empty());
        assert_eq!(get("clock", "seen"), None);
    });
}
