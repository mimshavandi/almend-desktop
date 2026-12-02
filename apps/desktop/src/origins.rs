//! Data origin and retention in the app (ADR-0022): which rule an origin has, where the
//! chat model runs, and whether content may go to it.

use crate::error::IpcResult;
use crate::settings::Settings;
use dn_core::model::ModelRef;
use dn_core::origin::{Locality, OriginId, Origins, Rule, rule_named};
use dn_store::retention::{PresentFn, RemoveFn};

/// Every store of content from a connected service, copies first and the source last
/// (`dn_store::retention::run`): stored tool results, the tool ledger, memory, artifacts,
/// the knowledge index, then chat messages and titles.
pub const REMOVERS: &[RemoveFn] = &[
    dn_tools::results::remove_by_origin,
    dn_tools::ledger::remove_by_origin,
    dn_memory::remove_by_origin,
    dn_artifacts::store::remove_by_origin,
    dn_knowledge::remove_by_origin,
    dn_store::retention::remove_by_origin,
];

/// The same stores' origins, for the age sweep.
pub const PRESENT: &[PresentFn] = &[
    dn_tools::results::origins_present,
    dn_tools::ledger::origins_present,
    dn_memory::origins_present,
    dn_artifacts::store::origins_present,
    dn_knowledge::origins_present,
    dn_store::retention::origins_present,
];

/// How often the age sweep runs while the app is open (it also runs at start-up).
pub const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Removes what came from tool server `server_id` when its access ends (removed, signed
/// out, or its sign-in refused), if its data rule says so (ADR-0022 §3). The revocation is
/// recorded in the same transaction, so content stored later (after signing in again) is
/// kept, and the removal runs again at every start. Returns how many rows changed.
pub fn purge_server(
    db: &mut dn_store::Connection,
    settings: &Settings,
    server_id: &str,
) -> dn_store::Result<usize> {
    let Ok(origin) = OriginId::mcp(server_id) else {
        return Ok(0);
    };
    if !rule_for(settings, &origin).is_some_and(|r| r.purge_on_revoke) {
        return Ok(0);
    }
    dn_store::retention::revoke_and_remove(db, &origin, REMOVERS)
}

/// At start-up: every revocation recorded so far runs again (content synced in after it,
/// or left by work that was interrupted, goes too), then content past its rule's age goes.
/// Returns how many rows changed.
pub fn on_start(db: &mut dn_store::Connection, settings: &Settings) -> dn_store::Result<usize> {
    let mut changed = 0;
    for removal in dn_store::retention::recorded_revocations(db)? {
        changed += dn_store::retention::run(db, &removal, REMOVERS)?;
    }
    Ok(changed + sweep(db, settings)?)
}

/// Removes content past its rule's age (ADR-0022 §2).
pub fn sweep(db: &mut dn_store::Connection, settings: &Settings) -> dn_store::Result<usize> {
    dn_store::retention::sweep(db, |o| rule_for(settings, o), PRESENT, REMOVERS)
}

impl crate::state::AppState {
    /// [`purge_server`] on the app's database. Blocking.
    pub fn purge_server_content(&self, server_id: &str) -> IpcResult<usize> {
        let settings = self.settings()?;
        Ok(purge_server(&mut *self.db()?, &settings, server_id)?)
    }

    /// [`on_start`] on the app's database: recorded revocations run again (output a call
    /// still running at the revocation wrote afterwards goes too), then the age sweep.
    /// Blocking.
    pub fn sweep_expired(&self) -> IpcResult<usize> {
        let settings = self.settings()?;
        Ok(on_start(&mut *self.db()?, &settings)?)
    }

    /// Runs [`Self::sweep_expired`] every [`SWEEP_EVERY`] while the app is open.
    pub(crate) fn start_retention_sweep(self: &std::sync::Arc<Self>) {
        let state = std::sync::Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(SWEEP_EVERY).await;
                let Some(st) = state.upgrade() else { return };
                match tauri::async_runtime::spawn_blocking(move || st.sweep_expired()).await {
                    Ok(Ok(0)) => {}
                    Ok(Ok(n)) => tracing::info!("removed {n} expired item(s) of content"),
                    Ok(Err(e)) => tracing::warn!("expired content sweep: {}", e.message),
                    Err(e) => tracing::warn!("expired content sweep: {e}"),
                }
            }
        });
    }
}

/// The rule for content of `origin`: the one saved with its server (from its Connect
/// entry's `data_rules`). Tagged content of a tool server without a saved rule follows
/// [`ORPHAN_RULE`]: only a server with a rule tags its content, so it had one. That covers
/// a server that's gone (removed by an older build, or content synced in from a device
/// that has it) and one added again under the same id without its rule.
pub fn rule_for(settings: &Settings, origin: &OriginId) -> Option<Rule> {
    if let Some(rule) = settings
        .data_rules
        .get(origin.as_str())
        .and_then(|name| rule_named(name))
    {
        return Some(rule);
    }
    origin
        .as_str()
        .starts_with("mcp:")
        .then(|| rule_named(ORPHAN_RULE))
        .flatten()
}

/// The rule of tagged tool-server content without a saved rule: the strictest there is.
pub const ORPHAN_RULE: &str = "provider_mail";

/// Where `model` runs: in this app, on a server on this computer or the local network
/// (an endpoint `dn_providers::is_local_host` accepts), or in the cloud.
/// (ADR-0022 §4a) A server at a local address counts as local only once the person said
/// it answers by itself: one not answered, or that passes requests on, counts as cloud,
/// and so does a model Ollama runs on its cloud (a name ending in `-cloud`), wherever.
pub fn locality(settings: &Settings, model: &ModelRef) -> Locality {
    match model {
        ModelRef::Local { .. } => Locality::OnDevice,
        ModelRef::Remote {
            endpoint_id,
            model_id,
        } => {
            if is_ollama_cloud(model_id) {
                return Locality::Cloud;
            }
            let Some(server) = settings
                .remote_servers
                .iter()
                .find(|s| &s.id == endpoint_id)
            else {
                return Locality::Cloud;
            };
            let local_address = url::Url::parse(&server.base_url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .is_some_and(|h| dn_providers::is_local_host(&h));
            if local_address && server.forwards == Some(false) {
                Locality::LocalNetwork
            } else {
                Locality::Cloud
            }
        }
        ModelRef::Byok { .. } => Locality::Cloud,
    }
}

/// A model Ollama runs on its own cloud: `gpt-oss:120b-cloud`, `qwen3-coder:cloud`, in any
/// case, with spaces around or a `:latest` tag after.
pub fn is_ollama_cloud(model_id: &str) -> bool {
    let id = model_id.trim().to_ascii_lowercase();
    let id = id.strip_suffix(":latest").unwrap_or(&id);
    id.ends_with("-cloud") || id.ends_with(":cloud")
}

/// The first origin of `origins` whose content needs consent to go to a model at
/// `locality` and doesn't have it.
pub fn missing_consent(
    settings: &Settings,
    origins: &Origins,
    locality: Locality,
) -> Option<OriginId> {
    if !locality.needs_consent() {
        return None;
    }
    origins
        .iter()
        .map(|(id, _)| id)
        .find(|id| {
            rule_for(settings, id).is_some_and(|r| r.cloud_consent)
                && !settings.cloud_consent.contains(id.as_str())
        })
        .cloned()
}

/// The service's name for the person: the tool server's name, or the connector's.
pub fn service_name(settings: &Settings, origin: &OriginId) -> String {
    let id = origin.as_str();
    if let Some(server) = id.strip_prefix("mcp:")
        && let Some(s) = settings.mcp_servers.iter().find(|s| s.id == server)
    {
        return s.display_name.clone().unwrap_or_else(|| s.id.clone());
    }
    match id {
        "plugin:outlook" => "Outlook".into(),
        _ => id.split_once(':').map_or(id, |(_, rest)| rest).to_owned(),
    }
}

/// What the person sees when content can't go to their cloud model.
pub fn consent_message(settings: &Settings, origin: &OriginId) -> String {
    let name = service_name(settings, origin);
    format!(
        "This chat has content from {name}. Allow {name}'s content to go to your cloud \
         model in its settings under Tools, or choose a local model."
    )
}

/// The origins of a chat's stored content (messages not yet removed, and a generated
/// title): what a turn in it puts in front of the model.
pub fn chat_origins(
    db: &dn_store::Connection,
    conversation_id: dn_core::Id,
) -> dn_store::Result<Origins> {
    let mut all = dn_store::chat::get_conversation(db, conversation_id)?.title_origins;
    for m in dn_store::chat::list_messages(db, conversation_id)? {
        if !m.redacted {
            all = all.union(&m.origins);
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::origin::Stamp;

    fn tagged(id: &str) -> Origins {
        Origins::one(
            OriginId::new(id).unwrap(),
            Stamp {
                generation: 1,
                first_at_ms: 1,
            },
        )
    }

    /// Content of a server that's gone still needs consent for a cloud model.
    #[test]
    fn content_of_a_server_thats_gone_keeps_the_strictest_rule() {
        let mut s = Settings::default();
        let gone = OriginId::new("mcp:oldmail").unwrap();
        assert_eq!(rule_for(&s, &gone), rule_named(ORPHAN_RULE));
        assert!(missing_consent(&s, &tagged("mcp:oldmail"), Locality::Cloud).is_some());
        s.mcp_servers
            .push(dn_tools::McpServerConfig::stdio("oldmail", "x", vec![]));
        assert_eq!(
            rule_for(&s, &gone),
            rule_named(ORPHAN_RULE),
            "review of #650: added again under the same id, without its rule"
        );
        assert_eq!(
            rule_for(&s, &OriginId::new("plugin:outlook").unwrap()),
            None
        );
    }

    #[test]
    fn consent_is_needed_only_for_ruled_origins_on_a_cloud_model() {
        let mut s = Settings::default();
        let gmail = tagged("mcp:gmail");
        // An add-on's own origin has no rule: nothing to ask.
        assert_eq!(
            missing_consent(&s, &tagged("plugin:notes"), Locality::Cloud),
            None
        );
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        assert_eq!(
            missing_consent(&s, &gmail, Locality::Cloud).map(|o| o.to_string()),
            Some("mcp:gmail".into())
        );
        assert_eq!(missing_consent(&s, &gmail, Locality::OnDevice), None);
        assert_eq!(missing_consent(&s, &gmail, Locality::LocalNetwork), None);
        s.cloud_consent.insert("mcp:gmail".into());
        assert_eq!(missing_consent(&s, &gmail, Locality::Cloud), None);
        assert!(consent_message(&s, &OriginId::new("mcp:gmail").unwrap()).contains("gmail"));
    }

    #[test]
    fn where_a_model_runs() {
        let mut s = Settings::default();
        let server = |id: &str, url: &str, forwards: Option<bool>| {
            let mut v = serde_json::json!({ "id": id, "name": id, "base_url": url });
            if let Some(f) = forwards {
                v["forwards"] = f.into();
            }
            serde_json::from_value(v).unwrap()
        };
        s.remote_servers
            .push(server("ollama", "http://localhost:11434/v1", Some(false)));
        s.remote_servers
            .push(server("unasked", "http://localhost:1234/v1", None));
        s.remote_servers
            .push(server("proxy", "http://llm.corp.internal/v1", Some(true)));
        s.remote_servers
            .push(server("hosted", "https://vllm.example.com/v1", Some(false)));
        let m = |r: &str| r.parse::<ModelRef>().unwrap();
        // The built-in engine, and a local server the person said answers by itself: local.
        assert_eq!(locality(&s, &m("local:qwen")), Locality::OnDevice);
        assert_eq!(
            locality(&s, &m("remote:ollama:llama")),
            Locality::LocalNetwork
        );
        // ADR-0022 §4a: Ollama's cloud models, a server not answered yet, one that passes
        // requests on, and one at an address that isn't local all count as cloud.
        for cloud in [
            "remote:ollama:gpt-oss:120b-cloud",
            "remote:ollama:qwen3-coder:cloud",
            "remote:ollama:model-cloud:latest",
            "remote:ollama:x:cloud ",
            "remote:ollama:X:CLOUD",
            "remote:ollama:a:b-cloud:latest",
            "remote:unasked:llama",
            "remote:proxy:llama",
            "remote:hosted:llama",
            "remote:gone:llama",
            "byok:openai:gpt",
        ] {
            assert_eq!(locality(&s, &m(cloud)), Locality::Cloud, "{cloud}");
        }
        // And so need consent for a ruled service's content.
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        let mail = tagged("mcp:gmail");
        assert!(missing_consent(&s, &mail, locality(&s, &m("remote:unasked:llama"))).is_some());
        assert!(missing_consent(&s, &mail, locality(&s, &m("remote:ollama:llama"))).is_none());
    }

    // ---- removal of connected services' content (ADR-0022 §3, #484)

    const MAIL: &str = "zebrafinch";

    /// `text` from `origin` in every store: a chat message and its title, a stored tool
    /// result, a ledger row, a memory, an artifact and the knowledge index.
    pub(crate) fn seed_everywhere(db: &dn_store::Connection, origin: &OriginId, text: &str) {
        tagged_message(db, origin, text);
        let conv = dn_store::chat::create_conversation(db, "y").unwrap();
        // Like the crates' sentinels: generation 0, at time 0.
        let tag = Origins::one(
            origin.clone(),
            Stamp {
                generation: 0,
                first_at_ms: 0,
            },
        );
        dn_tools::results::seed_sentinel_for_tests(db, conv.id, origin, text).unwrap();
        let cap = format!("mcp.{}.search", origin.as_str().trim_start_matches("mcp:"));
        let key = format!("{cap}|conv:{}|field:id={text}", conv.id);
        dn_tools::ledger::claim(
            db,
            &key,
            &cap,
            &format!("conv:{}", conv.id),
            &serde_json::json!({ "q": text }),
        )
        .unwrap();
        dn_tools::ledger::succeed(db, &key, &serde_json::json!(text)).unwrap();
        // Tagged by hand: a claim refuses generation 0 once anything is revoked, and this
        // row stands for one written before (or synced in after) a revocation.
        db.execute(
            "UPDATE tool_ledger_runs SET origins = ?2 WHERE idempotency_key = ?1",
            rusqlite::params![key, tag.to_json()],
        )
        .unwrap();
        dn_memory::seed_sentinel_for_tests(db, origin, text).unwrap();
        dn_artifacts::store::seed_sentinel_for_tests(db, conv.id, origin, text).unwrap();
        // Its seam records a citation under a fixed id: once per database.
        let cited: i64 = db
            .query_row("SELECT count(*) FROM knowledge_sources", [], |r| r.get(0))
            .unwrap();
        if cited == 0 {
            dn_knowledge::seed_sentinel_for_tests(db, &format!("src-{}", conv.id), origin, text)
                .unwrap();
        }
    }

    /// Every table with `text` anywhere in a row.
    pub(crate) fn tables_holding(db: &dn_store::Connection, text: &str) -> Vec<String> {
        let tables: Vec<String> = db
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut found = Vec::new();
        for t in tables {
            let mut st = db.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
            let cols = st.column_count();
            let mut rows = st.query([]).unwrap();
            'rows: while let Some(row) = rows.next().unwrap() {
                for i in 0..cols {
                    let hit = match row.get_ref(i).unwrap() {
                        rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => {
                            String::from_utf8_lossy(b).contains(text)
                        }
                        _ => false,
                    };
                    if hit {
                        found.push(t.clone());
                        break 'rows;
                    }
                }
            }
        }
        found
    }

    fn ruled(st: &crate::state::AppState, server: &str) {
        let mut s = st.settings().unwrap();
        s.data_rules
            .insert(format!("mcp:{server}"), "provider_mail".into());
        st.save_settings(&s).unwrap();
    }

    fn app() -> std::sync::Arc<crate::state::AppState> {
        let conn = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        std::sync::Arc::new(crate::state::AppState::new(
            conn,
            crate::models::ModelRegistry::default(),
            crate::secrets::Keys::memory(),
        ))
    }

    fn server(st: &std::sync::Arc<crate::state::AppState>, id: &str) {
        let input = crate::mcp::ServerInput {
            id: id.into(),
            name: None,
            transport: crate::mcp::TransportInput::StreamableHttp {
                url: format!("https://{id}.example.test/mcp"),
                headers: vec![],
                oauth: true,
                scopes: vec![],
                client_id: None,
                client_secret: None,
            },
        };
        st.save_mcp_server(&input, None).unwrap();
    }

    #[test]
    fn removing_a_ruled_server_removes_its_content_from_every_store() {
        let st = app();
        server(&st, "gmail");
        server(&st, "notes");
        ruled(&st, "gmail");
        {
            let db = st.db().unwrap();
            seed_everywhere(&db, &OriginId::mcp("gmail").unwrap(), MAIL);
            assert!(
                tables_holding(&db, MAIL).len() >= 6,
                "{:?}",
                tables_holding(&db, MAIL)
            );
        }
        st.remove_mcp_server_for_undo("gmail").unwrap();
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
        // The rule went with the server; Undo brings the server back, not the content.
        st.restore_mcp_server_config("gmail").unwrap();
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
        assert_eq!(
            st.settings()
                .unwrap()
                .data_rules
                .get("mcp:gmail")
                .map(String::as_str),
            Some("provider_mail"),
            "Undo restores the rule"
        );
        // Content stored after the removal (a later generation) is kept when the
        // removal runs again at start-up.
        let settings = st.settings().unwrap();
        let mut db = st.db().unwrap();
        tagged_message(&db, &OriginId::mcp("gmail").unwrap(), "afterwards");
        on_start(&mut db, &settings).unwrap();
        assert_eq!(
            tables_holding(&db, "afterwards"),
            vec!["store_messages".to_owned()]
        );
    }

    #[test]
    fn signing_out_removes_tagged_content_and_keeps_the_rest() {
        let st = app();
        server(&st, "gmail");
        server(&st, "notes");
        ruled(&st, "gmail");
        {
            let db = st.db().unwrap();
            seed_everywhere(&db, &OriginId::mcp("gmail").unwrap(), MAIL);
            // A server without a rule never tags its results: its content is untagged.
            let conv = dn_store::chat::create_conversation(&db, "n").unwrap();
            dn_store::chat::add_message(
                &db,
                conv.id,
                dn_store::chat::NewMessage::user_text("notetext from my notes"),
            )
            .unwrap();
            // Left tagged by "notes" under a rule it no longer has (added again under the
            // same id): it still goes when access ends (review of #650).
            tagged_message(&db, &OriginId::mcp("notes").unwrap(), "leftover");
        }
        st.sign_out_mcp_server("notes").unwrap();
        st.sign_out_mcp_server("gmail").unwrap();
        let db = st.db().unwrap();
        assert_eq!(tables_holding(&db, MAIL), Vec::<String>::new());
        assert_eq!(tables_holding(&db, "leftover"), Vec::<String>::new());
        assert_eq!(
            tables_holding(&db, "notetext"),
            vec!["store_messages".to_owned()]
        );
    }

    /// Security review: moving a ruled server to another address ends the access its
    /// content was read with (its sign-in goes too); renaming it doesn't.
    #[test]
    fn moving_a_ruled_server_removes_its_content_and_renaming_it_keeps_it() {
        let st = app();
        server(&st, "gmail");
        ruled(&st, "gmail");
        tagged_message(&st.db().unwrap(), &OriginId::mcp("gmail").unwrap(), MAIL);
        let edit = |name: Option<&str>, host: &str| crate::mcp::ServerInput {
            id: "gmail".into(),
            name: name.map(str::to_owned),
            transport: crate::mcp::TransportInput::StreamableHttp {
                url: format!("https://{host}/mcp"),
                headers: vec![],
                oauth: true,
                scopes: vec![],
                client_id: None,
                client_secret: None,
            },
        };
        st.save_mcp_server(&edit(Some("Mail"), "gmail.example.test"), Some("gmail"))
            .unwrap();
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            vec!["store_messages".to_owned()]
        );
        st.save_mcp_server(&edit(Some("Mail"), "elsewhere.example.test"), Some("gmail"))
            .unwrap();
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
    }

    /// A ruled server whose sign-in is gone or refused at connect (needs_auth) loses its
    /// content: the service's access ended.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_ruled_server_that_needs_sign_in_again_loses_its_content() {
        let mut st = crate::state::AppState::new(
            dn_store::open_in_memory(&crate::state::migration_sets()).unwrap(),
            crate::models::ModelRegistry::default(),
            crate::secrets::Keys::memory(),
        );
        let ledger = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        let (gate, _rx) = dn_tools::ApprovalGate::new(4);
        let exec = std::sync::Arc::new(dn_tools::Executor::new(
            std::sync::Arc::new(gate),
            std::sync::Arc::new(std::sync::Mutex::new(ledger)),
        ));
        st.executor = Some(std::sync::Arc::clone(&exec));
        let st = std::sync::Arc::new(st);
        server(&st, "gmail");
        ruled(&st, "gmail");
        seed_everywhere(&st.db().unwrap(), &OriginId::mcp("gmail").unwrap(), MAIL);
        let cfg = st.mcp_server("gmail").unwrap();
        let epoch = st.mcp_epoch_now();
        st.connect_mcp_server(&exec, cfg, epoch).await;
        let status = &st.mcp_statuses()["gmail"];
        assert_eq!(status.state, "needs_auth");
        assert!(
            status
                .message
                .as_deref()
                .unwrap_or("")
                .contains("sign-in ended, so what came from it was removed"),
            "{:?}",
            status.message
        );
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
    }

    /// At start-up, a revocation recorded earlier runs again (content synced in after it),
    /// and content past its rule's age goes, also of a server that's gone (its rule went
    /// with it) or one here without its saved rule.
    #[test]
    fn start_up_repeats_revocations_and_removes_expired_content() {
        let dir = std::env::temp_dir().join(format!("dn-app-retention-{}", dn_core::Id::new()));
        let path = dir.join("db.sqlite3");
        {
            let mut c = dn_store::open(&path, &crate::state::migration_sets()).unwrap();
            let mut s = Settings::default();
            s.data_rules
                .insert("mcp:gmail".into(), "provider_mail".into());
            s.data_rules
                .insert("mcp:calendar".into(), "provider_mail".into());
            s.mcp_servers.push(dn_tools::McpServerConfig::stdio(
                "notes",
                "notes-server",
                vec![],
            ));
            crate::settings::save(&c, &s).unwrap();
            let gmail = OriginId::mcp("gmail").unwrap();
            dn_store::retention::revoke_and_remove(&mut c, &gmail, REMOVERS).unwrap();
            // Arrived after the revocation, from before it (generation 0, as from a sync).
            seed_everywhere(&c, &gmail, MAIL);
            // Old content of a ruled origin that was never revoked (seeded at time 0), and
            // of a server here without a saved rule (added again under the same id).
            seed_everywhere(&c, &OriginId::mcp("calendar").unwrap(), "meetingtext");
            seed_everywhere(&c, &OriginId::mcp("notes").unwrap(), "notetext");
            // A server that's gone, with no rule left: content synced in from elsewhere.
            seed_everywhere(&c, &OriginId::mcp("oldmail").unwrap(), "orphantext");
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = crate::state::AppState::open_for_tests(&path).unwrap();
            let db = st.db().unwrap();
            // The revoked origin's reply was stamped at its current generation: kept.
            assert_eq!(tables_holding(&db, MAIL), vec!["store_messages".to_owned()]);
            // Calendar's content stamped at time 0 is gone; its reply and memory, stamped
            // now, are kept.
            let kept = tables_holding(&db, "meetingtext");
            assert!(kept.contains(&"store_messages".to_owned()), "{kept:?}");
            assert!(
                kept.iter()
                    .all(|t| t == "store_messages" || t.starts_with("memory_")),
                "{kept:?}"
            );
            for text in ["notetext", "orphantext"] {
                let left = tables_holding(&db, text);
                assert!(
                    left.iter()
                        .all(|t| t == "store_messages" || t.starts_with("memory_")),
                    "{text}: only what was stamped now is left: {left:?}"
                );
            }
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A chat reply with `text`, stamped as content of `origin` stored now.
    fn tagged_message(db: &dn_store::Connection, origin: &OriginId, text: &str) {
        let conv = dn_store::chat::create_conversation(db, "x").unwrap();
        let tag = Origins::one(
            origin.clone(),
            dn_store::retention::stamp(db, origin).unwrap(),
        );
        let a = dn_store::chat::add_message(
            db,
            conv.id,
            dn_store::chat::NewMessage::assistant_placeholder(None),
        )
        .unwrap();
        dn_store::chat::finish_message_with_origins(
            db,
            a.id,
            dn_store::chat::MessageOutcome {
                content: vec![dn_core::chat::ContentPart::Text {
                    text: format!("{text} in a reply"),
                }],
                tool_calls: vec![],
                status: dn_store::chat::MessageStatus::Complete,
                finish_reason: None,
                error: None,
            },
            &tag,
        )
        .unwrap();
    }

    // ---- removal of connected services' content (ADR-0022 §3, #484)

    const MAIL: &str = "zebrafinch";

    /// `text` from `origin` in every store: a chat message and its title, a stored tool
    /// result, a ledger row, a memory, an artifact and the knowledge index.
    pub(crate) fn seed_everywhere(db: &dn_store::Connection, origin: &OriginId, text: &str) {
        tagged_message(db, origin, text);
        let conv = dn_store::chat::create_conversation(db, "y").unwrap();
        // Like the crates' sentinels: generation 0, at time 0.
        let tag = Origins::one(
            origin.clone(),
            Stamp {
                generation: 0,
                first_at_ms: 0,
            },
        );
        dn_tools::results::seed_sentinel_for_tests(db, conv.id, origin, text).unwrap();
        let cap = format!("mcp.{}.search", origin.as_str().trim_start_matches("mcp:"));
        let key = format!("{cap}|conv:{}|field:id={text}", conv.id);
        dn_tools::ledger::claim(
            db,
            &key,
            &cap,
            &format!("conv:{}", conv.id),
            &serde_json::json!({ "q": text }),
        )
        .unwrap();
        dn_tools::ledger::succeed(db, &key, &serde_json::json!(text)).unwrap();
        // Tagged by hand: a claim refuses generation 0 once anything is revoked, and this
        // row stands for one written before (or synced in after) a revocation.
        db.execute(
            "UPDATE tool_ledger_runs SET origins = ?2 WHERE idempotency_key = ?1",
            rusqlite::params![key, tag.to_json()],
        )
        .unwrap();
        dn_memory::seed_sentinel_for_tests(db, origin, text).unwrap();
        dn_artifacts::store::seed_sentinel_for_tests(db, conv.id, origin, text).unwrap();
        // Its seam records a citation under a fixed id: once per database.
        let cited: i64 = db
            .query_row("SELECT count(*) FROM knowledge_sources", [], |r| r.get(0))
            .unwrap();
        if cited == 0 {
            dn_knowledge::seed_sentinel_for_tests(db, &format!("src-{}", conv.id), origin, text)
                .unwrap();
        }
    }

    /// Every table with `text` anywhere in a row.
    pub(crate) fn tables_holding(db: &dn_store::Connection, text: &str) -> Vec<String> {
        let tables: Vec<String> = db
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut found = Vec::new();
        for t in tables {
            let mut st = db.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
            let cols = st.column_count();
            let mut rows = st.query([]).unwrap();
            'rows: while let Some(row) = rows.next().unwrap() {
                for i in 0..cols {
                    let hit = match row.get_ref(i).unwrap() {
                        rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => {
                            String::from_utf8_lossy(b).contains(text)
                        }
                        _ => false,
                    };
                    if hit {
                        found.push(t.clone());
                        break 'rows;
                    }
                }
            }
        }
        found
    }

    fn ruled(st: &crate::state::AppState, server: &str) {
        let mut s = st.settings().unwrap();
        s.data_rules
            .insert(format!("mcp:{server}"), "provider_mail".into());
        st.save_settings(&s).unwrap();
    }

    fn app() -> std::sync::Arc<crate::state::AppState> {
        let conn = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        std::sync::Arc::new(crate::state::AppState::new(
            conn,
            crate::models::ModelRegistry::default(),
            crate::secrets::Keys::memory(),
        ))
    }

    fn server(st: &std::sync::Arc<crate::state::AppState>, id: &str) {
        let input = crate::mcp::ServerInput {
            id: id.into(),
            name: None,
            transport: crate::mcp::TransportInput::StreamableHttp {
                url: format!("https://{id}.example.test/mcp"),
                headers: vec![],
                oauth: true,
                scopes: vec![],
                client_id: None,
                client_secret: None,
            },
        };
        st.save_mcp_server(&input, None).unwrap();
    }

    #[test]
    fn removing_a_ruled_server_removes_its_content_from_every_store() {
        let st = app();
        server(&st, "gmail");
        server(&st, "notes");
        ruled(&st, "gmail");
        {
            let db = st.db().unwrap();
            seed_everywhere(&db, &OriginId::mcp("gmail").unwrap(), MAIL);
            assert!(
                tables_holding(&db, MAIL).len() >= 6,
                "{:?}",
                tables_holding(&db, MAIL)
            );
        }
        st.remove_mcp_server_for_undo("gmail").unwrap();
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
        // The rule went with the server; Undo brings the server back, not the content.
        st.restore_mcp_server_config("gmail").unwrap();
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
        assert_eq!(
            st.settings()
                .unwrap()
                .data_rules
                .get("mcp:gmail")
                .map(String::as_str),
            Some("provider_mail"),
            "Undo restores the rule"
        );
        // Content stored after the removal (a later generation) is kept when the
        // removal runs again at start-up.
        let settings = st.settings().unwrap();
        let mut db = st.db().unwrap();
        tagged_message(&db, &OriginId::mcp("gmail").unwrap(), "afterwards");
        on_start(&mut db, &settings).unwrap();
        assert_eq!(
            tables_holding(&db, "afterwards"),
            vec!["store_messages".to_owned()]
        );
    }

    #[test]
    fn signing_out_removes_tagged_content_and_keeps_the_rest() {
        let st = app();
        server(&st, "gmail");
        server(&st, "notes");
        ruled(&st, "gmail");
        {
            let db = st.db().unwrap();
            seed_everywhere(&db, &OriginId::mcp("gmail").unwrap(), MAIL);
            // A server without a rule never tags its results: its content is untagged.
            let conv = dn_store::chat::create_conversation(&db, "n").unwrap();
            dn_store::chat::add_message(
                &db,
                conv.id,
                dn_store::chat::NewMessage::user_text("notetext from my notes"),
            )
            .unwrap();
            // Left tagged by "notes" under a rule it no longer has (added again under the
            // same id): it still goes when access ends (review of #650).
            tagged_message(&db, &OriginId::mcp("notes").unwrap(), "leftover");
        }
        st.sign_out_mcp_server("notes").unwrap();
        st.sign_out_mcp_server("gmail").unwrap();
        let db = st.db().unwrap();
        assert_eq!(tables_holding(&db, MAIL), Vec::<String>::new());
        assert_eq!(tables_holding(&db, "leftover"), Vec::<String>::new());
        assert_eq!(
            tables_holding(&db, "notetext"),
            vec!["store_messages".to_owned()]
        );
    }

    /// Security review: moving a ruled server to another address ends the access its
    /// content was read with (its sign-in goes too); renaming it doesn't.
    #[test]
    fn moving_a_ruled_server_removes_its_content_and_renaming_it_keeps_it() {
        let st = app();
        server(&st, "gmail");
        ruled(&st, "gmail");
        tagged_message(&st.db().unwrap(), &OriginId::mcp("gmail").unwrap(), MAIL);
        let edit = |name: Option<&str>, host: &str| crate::mcp::ServerInput {
            id: "gmail".into(),
            name: name.map(str::to_owned),
            transport: crate::mcp::TransportInput::StreamableHttp {
                url: format!("https://{host}/mcp"),
                headers: vec![],
                oauth: true,
                scopes: vec![],
                client_id: None,
                client_secret: None,
            },
        };
        st.save_mcp_server(&edit(Some("Mail"), "gmail.example.test"), Some("gmail"))
            .unwrap();
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            vec!["store_messages".to_owned()]
        );
        st.save_mcp_server(&edit(Some("Mail"), "elsewhere.example.test"), Some("gmail"))
            .unwrap();
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
    }

    /// A ruled server whose sign-in is gone or refused at connect (needs_auth) loses its
    /// content: the service's access ended.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_ruled_server_that_needs_sign_in_again_loses_its_content() {
        let mut st = crate::state::AppState::new(
            dn_store::open_in_memory(&crate::state::migration_sets()).unwrap(),
            crate::models::ModelRegistry::default(),
            crate::secrets::Keys::memory(),
        );
        let ledger = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        let (gate, _rx) = dn_tools::ApprovalGate::new(4);
        let exec = std::sync::Arc::new(dn_tools::Executor::new(
            std::sync::Arc::new(gate),
            std::sync::Arc::new(std::sync::Mutex::new(ledger)),
        ));
        st.executor = Some(std::sync::Arc::clone(&exec));
        let st = std::sync::Arc::new(st);
        server(&st, "gmail");
        ruled(&st, "gmail");
        seed_everywhere(&st.db().unwrap(), &OriginId::mcp("gmail").unwrap(), MAIL);
        let cfg = st.mcp_server("gmail").unwrap();
        let epoch = st.mcp_epoch_now();
        st.connect_mcp_server(&exec, cfg, epoch).await;
        let status = &st.mcp_statuses()["gmail"];
        assert_eq!(status.state, "needs_auth");
        assert!(
            status
                .message
                .as_deref()
                .unwrap_or("")
                .contains("sign-in ended, so what came from it was removed"),
            "{:?}",
            status.message
        );
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
    }

    /// At start-up, a revocation recorded earlier runs again (content synced in after it),
    /// and content past its rule's age goes, also of a server that's gone (its rule went
    /// with it) or one here without its saved rule.
    #[test]
    fn start_up_repeats_revocations_and_removes_expired_content() {
        let dir = std::env::temp_dir().join(format!("dn-app-retention-{}", dn_core::Id::new()));
        let path = dir.join("db.sqlite3");
        {
            let mut c = dn_store::open(&path, &crate::state::migration_sets()).unwrap();
            let mut s = Settings::default();
            s.data_rules
                .insert("mcp:gmail".into(), "provider_mail".into());
            s.data_rules
                .insert("mcp:calendar".into(), "provider_mail".into());
            s.mcp_servers.push(dn_tools::McpServerConfig::stdio(
                "notes",
                "notes-server",
                vec![],
            ));
            crate::settings::save(&c, &s).unwrap();
            let gmail = OriginId::mcp("gmail").unwrap();
            dn_store::retention::revoke_and_remove(&mut c, &gmail, REMOVERS).unwrap();
            // Arrived after the revocation, from before it (generation 0, as from a sync).
            seed_everywhere(&c, &gmail, MAIL);
            // Old content of a ruled origin that was never revoked (seeded at time 0), and
            // of a server here without a saved rule (added again under the same id).
            seed_everywhere(&c, &OriginId::mcp("calendar").unwrap(), "meetingtext");
            seed_everywhere(&c, &OriginId::mcp("notes").unwrap(), "notetext");
            // A server that's gone, with no rule left: content synced in from elsewhere.
            seed_everywhere(&c, &OriginId::mcp("oldmail").unwrap(), "orphantext");
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = crate::state::AppState::open_for_tests(&path).unwrap();
            let db = st.db().unwrap();
            // The revoked origin's reply was stamped at its current generation: kept.
            assert_eq!(tables_holding(&db, MAIL), vec!["store_messages".to_owned()]);
            // Calendar's content stamped at time 0 is gone; its reply and memory, stamped
            // now, are kept.
            let kept = tables_holding(&db, "meetingtext");
            assert!(kept.contains(&"store_messages".to_owned()), "{kept:?}");
            assert!(
                kept.iter()
                    .all(|t| t == "store_messages" || t.starts_with("memory_")),
                "{kept:?}"
            );
            for text in ["notetext", "orphantext"] {
                let left = tables_holding(&db, text);
                assert!(
                    left.iter()
                        .all(|t| t == "store_messages" || t.starts_with("memory_")),
                    "{text}: only what was stamped now is left: {left:?}"
                );
            }
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A chat reply with `text`, stamped as content of `origin` stored now.
    fn tagged_message(db: &dn_store::Connection, origin: &OriginId, text: &str) {
        let conv = dn_store::chat::create_conversation(db, "x").unwrap();
        let tag = Origins::one(
            origin.clone(),
            dn_store::retention::stamp(db, origin).unwrap(),
        );
        let a = dn_store::chat::add_message(
            db,
            conv.id,
            dn_store::chat::NewMessage::assistant_placeholder(None),
        )
        .unwrap();
        dn_store::chat::finish_message_with_origins(
            db,
            a.id,
            dn_store::chat::MessageOutcome {
                content: vec![dn_core::chat::ContentPart::Text {
                    text: format!("{text} in a reply"),
                }],
                tool_calls: vec![],
                status: dn_store::chat::MessageStatus::Complete,
                finish_reason: None,
                error: None,
            },
            &tag,
        )
        .unwrap();
    }
}
