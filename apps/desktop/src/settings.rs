//! App settings (T-SHELL-02), stored as JSON values in the app's own `app_settings`
//! table. The app collects no usage data; `telemetry_enabled` is kept only so older saved
//! settings still load (T-STORE-11 removed the switch).

use dn_core::model::{Capability, ModelRef};
use dn_store::{Connection, Result, StoreError, now_ms};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The app's migration set (name `app`), composed by `dn_store::open`.
pub fn migrations() -> &'static [&'static str] {
    &[
        "CREATE TABLE app_settings (
        key        TEXT    PRIMARY KEY NOT NULL,
        value      TEXT    NOT NULL,
        updated_at INTEGER NOT NULL
    );",
        // T-STORE-11: every keychain id dn-tools stored for an MCP server, so "Delete all
        // local data" also finds secrets of servers no longer in settings (the keychain
        // can't be listed).
        "CREATE TABLE app_mcp_secret_ids (
        id         TEXT    PRIMARY KEY NOT NULL,
        created_at INTEGER NOT NULL
    );",
        // T-SHELL-08: local MCP servers the user allowed to start, per exact command line
        // (program, arguments and env var names). A change asks again.
        "CREATE TABLE app_mcp_launch_approvals (
        server_id    TEXT    NOT NULL,
        command_line TEXT    NOT NULL,
        created_at   INTEGER NOT NULL,
        PRIMARY KEY (server_id, command_line)
    );",
    ]
}

/// Remembers that an MCP secret id was written to the keychain.
pub fn record_mcp_secret_id(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO app_mcp_secret_ids (id, created_at) VALUES (?1, ?2)",
        params![id, now_ms()],
    )?;
    Ok(())
}

/// Every MCP secret id ever written (and not yet forgotten).
pub fn known_mcp_secret_ids(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT id FROM app_mcp_secret_ids ORDER BY id")?;
    let ids = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(ids)
}

pub fn record_mcp_launch(conn: &Connection, server_id: &str, command_line: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO app_mcp_launch_approvals (server_id, command_line, created_at)
         VALUES (?1, ?2, ?3)",
        params![server_id, command_line, now_ms()],
    )?;
    Ok(())
}

pub fn mcp_launch_approved(conn: &Connection, server_id: &str, command_line: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM app_mcp_launch_approvals WHERE server_id = ?1 AND command_line = ?2",
            params![server_id, command_line],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The command lines a server was allowed to start with (kept for an Undo of its removal).
pub fn mcp_launches(conn: &Connection, server_id: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT command_line FROM app_mcp_launch_approvals WHERE server_id = ?1 ORDER BY command_line",
    )?;
    let lines = stmt
        .query_map([server_id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(lines)
}

pub fn forget_mcp_launches(conn: &Connection, server_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM app_mcp_launch_approvals WHERE server_id = ?1",
        [server_id],
    )?;
    Ok(())
}

pub fn forget_mcp_secret_id(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("DELETE FROM app_mcp_secret_ids WHERE id = ?1", [id])?;
    Ok(())
}

/// A model slot the shell exposes in settings.
#[derive(Clone, Debug, Serialize)]
pub struct SlotInfo {
    pub slot_id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub capability: Capability,
    /// Whether Settings shows the slot. A slot nothing reads yet stays valid in saved settings
    /// but is hidden, so the screen doesn't promise work the app doesn't do.
    #[serde(skip)]
    pub shown: bool,
}

pub const SLOTS: &[SlotInfo] = &[
    SlotInfo {
        slot_id: "chat",
        label: "New chats",
        description: "The model a new chat starts with. You can change it in any chat's model picker.",
        capability: Capability::Chat,
        shown: true,
    },
    SlotInfo {
        // The saved id stays `fast` (ModelTasks, #1667).
        slot_id: "fast",
        label: "Background jobs",
        description: "Background jobs, such as an add-on's morning brief. Choose a model on this computer to keep them private.",
        capability: Capability::Chat,
        shown: true,
    },
];

/// The most models kept per provider in [`Settings::models_seen`]: past it, only the models
/// the provider lists now, those chats or tasks name and those turned off are kept.
pub const MAX_MODELS_SEEN: usize = 2048;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// slot id → `ModelRef` string. Missing = not configured (never a silent fallback).
    pub slots: BTreeMap<String, String>,
    /// Slots that have had a model, chosen or filled by the first suitable model (#219):
    /// never filled automatically again, so a slot the user cleared stays empty.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub slots_filled: BTreeSet<String>,
    /// Unused: no telemetry exists, and the switch was removed (T-STORE-11). Kept so older
    /// saved settings round-trip.
    pub telemetry_enabled: bool,
    /// The user dismissed the first-run AI notice (T-STORE-09). "Delete all local data"
    /// clears it, so the notice shows again.
    pub ai_notice_seen: bool,
    /// Check for updates once when Almend starts (#95). Off by default; only self-updating
    /// direct downloads ever act on it.
    pub check_updates_at_launch: bool,
    /// Let chats with a pay-per-use model read each answer for things worth
    /// remembering. Off by default: each read is another request that costs money. A model on
    /// this computer or the local network is always allowed. A cloud model counts as paid unless its server was added from a free-plan preset (Settings › Memory).
    pub memory_from_paid_models: bool,
    /// The one-time "Check for updates when Almend starts?" question was answered (either
    /// way), so it isn't asked again.
    pub launch_check_offered: bool,
    /// The one-time note before the first incognito chat was read and accepted, so it is not
    /// shown again. "Delete all local data" clears it.
    pub incognito_intro_seen: bool,
    /// The address of the SearXNG instance the web search tool uses (http or https, the
    /// person's own). Empty or missing: no search tool. Read when Almend starts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_search_url: Option<String>,
    /// MCP servers the tool runtime connects to at startup (secret *ids* only).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mcp_servers: Vec<dn_tools::McpServerConfig>,
    /// The user's choice per tool ("always ask", "off", ...), keyed by capability id
    /// (`mcp.<server>.<tool>`); applied after every connect (T-SHELL-11).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_overrides: BTreeMap<String, dn_tools::CapabilityOverride>,
    /// server id → tool name → fingerprint of the tool as last reviewed (nothing is
    /// recorded on first connect, #567). Tools that are new or differ always ask until reviewed (T-SHELL-11).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub reviewed_tools: BTreeMap<String, BTreeMap<String, String>>,
    /// server id → hash of what the server runs or reaches (`tool_review::trust_hash`) when
    /// its tools were last taken as reviewed. A server whose hash differs now (it was edited
    /// outside the app) loses its review and its saved ways of asking.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reviewed_destinations: BTreeMap<String, String>,
    /// Per server added through Connect, what its catalogue entry says about its tools
    /// (risk levels, approval-required marks, only listed tools). #245, #332.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub connect_tools: BTreeMap<String, crate::connect::ToolRules>,
    /// Retention rule per origin (ADR-0022): `mcp:<server_id>` or `plugin:<id>` → a
    /// `dn_core::origin::rule_named` name. Set by Connect from the entry's `data_rules`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub data_rules: BTreeMap<String, String>,
    /// Origins whose content the person allowed to go to a cloud chat model (ADR-0022 §4).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub cloud_consent: std::collections::BTreeSet<String>,
    /// Origins the person has been asked about (allowed or not): Connect asks once per
    /// service, and "Not now" isn't asked again (ADR-0022 §4, #478).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub cloud_consent_asked: std::collections::BTreeSet<String>,
    /// OpenAI-compatible servers (T-PRV-05); their keys are in the keychain
    /// ([`RemoteServer::key_id`]). Managed by the server commands.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remote_servers: Vec<RemoteServer>,
    /// The chat models each provider's own API listed for the person's key (provider id →
    /// model ids), kept so the list is there offline. Set only by `refresh_provider_models`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub provider_models: BTreeMap<String, Vec<String>>,
    /// Context sizes the person set (model ref → tokens) for models whose provider doesn't
    /// report one and that aren't in the published table (ADR-0020 §2.1, design ContextSize).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub context_sizes: BTreeMap<String, u32>,
    /// Provider models (refs) that use their provider's own web search (#369). The search
    /// query goes to the provider; set only by `set_native_web_search`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub native_web_search: BTreeSet<String>,
    /// Provider models (refs) the person turned off (#1964): not offered anywhere a model is
    /// chosen, and refused if a chat or task still names one. Everything else is on; set
    /// only by `set_models_on` and, for newly listed dated versions, by the listing.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub models_off: BTreeSet<String>,
    /// Each provider's models listed for the person so far (provider id → model ids), so a
    /// model that's new can be told from one seen before (#1964): only a newly listed dated
    /// version starts off. It never shrinks on a failed or partial listing, and a model the
    /// person switched keeps that choice while it's here. At most [`MAX_MODELS_SEEN`] per
    /// provider; dropped with the provider's key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models_seen: BTreeMap<String, BTreeSet<String>>,
    /// Settings › Voice: dictation (ADR-0026 stage 1).
    pub voice: crate::voice::VoiceSettings,
    /// Where the person said they are, for Gemini's free-tier terms (#854). Asked, never
    /// guessed; `None` until answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gemini_region: Option<dn_providers::presets::Region>,
    /// Settings › General › Limits: the most tokens one answer may add to the chat: what it
    /// writes plus what its tools return (#1252), not the chat it was given. `None`: [`DEFAULT_ANSWER_TOKEN_LIMIT`]. Read when an
    /// answer starts, so a change applies to the next answer only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_token_limit: Option<u32>,
    /// Settings › Models: the thinking level a new chat starts with (#1548). `None`: Auto, the
    /// reasoning policy decides. The chat screen copies it into the chat when the chat is made,
    /// and only if the chat's model has that level; later changes touch no chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_thinking: Option<dn_core::chat::ThinkingLevel>,
    /// Settings › Plan: the end-of-trial reminders already shown (`crate::plan::reminder_key`),
    /// so each shows at most once (design PlanSettings: at most twice per trial).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub plan_reminders_shown: BTreeSet<String>,
}

/// The default of [`Settings::answer_token_limit`].
pub const DEFAULT_ANSWER_TOKEN_LIMIT: u32 = 200_000;
/// What the person may set it to (the same range as a model's context size).
pub const ANSWER_TOKEN_LIMIT: std::ops::RangeInclusive<u32> = 1_024..=10_000_000;

/// An OpenAI-compatible server (Ollama, LM Studio, llama.cpp, vLLM, a hosted gateway). Its
/// models are `remote:<id>:<model>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteServer {
    /// Lowercase letters, digits and `-`; unique; used in model refs.
    pub id: String,
    pub name: String,
    /// Checked by [`dn_providers::check_server_url`] (https, or http for local hosts).
    pub base_url: String,
    /// Which server it is (for its thinking switch), detected when added or refreshed.
    #[serde(default)]
    pub family: dn_providers::ServerFamily,
    /// The models it listed when added or last refreshed.
    #[serde(default)]
    pub models: Vec<RemoteModel>,
    /// Whether it sends requests on to another service (ADR-0022 §4a), as the person
    /// answered: `Some(false)` it answers by itself, `Some(true)` it passes them on,
    /// `None` not answered. Only a server at a local address that answers by itself counts
    /// as local. The answer belongs to `base_url`: changing the address resets it to `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwards: Option<bool>,
    /// The free-plan preset it was added from (`dn_providers::presets`), for its limits and
    /// data-use label (#854).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
}

impl RemoteServer {
    /// The keychain id of its optional key (`provider/remote.<id>`).
    pub fn key_id(&self) -> String {
        remote_key_id(&self.id)
    }

    pub fn model(&self, model_id: &str) -> Option<&RemoteModel> {
        self.models.iter().find(|m| m.id == model_id)
    }
}

pub fn remote_key_id(server_id: &str) -> String {
    format!("remote.{server_id}")
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RemoteModel {
    pub id: String,
    /// Tool calls as the server reports them; `None` when it doesn't say.
    #[serde(default)]
    pub tool_calls: Option<bool>,
    /// The user's answer for a model whose server doesn't say (`None`: not set).
    #[serde(default)]
    pub tool_calls_user: Option<bool>,
    #[serde(default)]
    pub embedding: bool,
    /// Whether the server says the model reads pictures, from Ollama's `/api/show` when the
    /// list was last read (#2079); `None` when it doesn't say, and its name decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<bool>,
    /// Ollama only: whether it runs the model on its cloud, from `/api/show` when the list
    /// was last read; `None` when that couldn't be read (counts as cloud, ADR-0022 §4a).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_remotely: Option<bool>,
    /// The hosts OpenRouter names for it, when listed from an OpenRouter preset (#854);
    /// `None` when not asked or the lookup failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosts: Option<Vec<String>>,
}

/// Whether `id` can name a remote server.
pub fn valid_server_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-')
}

impl Settings {
    /// The most tokens one answer may use now.
    pub fn answer_token_limit(&self) -> u32 {
        self.answer_token_limit
            .unwrap_or(DEFAULT_ANSWER_TOKEN_LIMIT)
    }

    pub fn validate(&self) -> std::result::Result<(), String> {
        self.voice.validate()?;
        if let Some(n) = self.answer_token_limit
            && !ANSWER_TOKEN_LIMIT.contains(&n)
        {
            return Err(format!(
                "The limit for one answer is a whole number of tokens, from {} to {}.",
                ANSWER_TOKEN_LIMIT.start(),
                ANSWER_TOKEN_LIMIT.end()
            ));
        }
        for (slot, model) in &self.slots {
            if !SLOTS.iter().any(|s| s.slot_id == slot) {
                return Err(format!("unknown slot `{slot}`"));
            }
            model
                .parse::<ModelRef>()
                .map_err(|e| format!("slot `{slot}`: {e}"))?;
        }
        for s in &self.mcp_servers {
            s.validate()
                .map_err(|e| format!("MCP server `{}`: {e}", s.id))?;
        }
        let mut ids = std::collections::HashSet::new();
        for r in &self.remote_servers {
            if !valid_server_id(&r.id) || !ids.insert(r.id.as_str()) {
                return Err(format!("server id `{}` is invalid or used twice", r.id));
            }
            dn_providers::check_server_url(&r.base_url)
                .map_err(|e| format!("server `{}`: {e}", r.name))?;
        }
        Ok(())
    }

    /// Takes the parts other commands manage (MCP servers, tool choices and reviews, context
    /// sizes) from
    /// `stored`, so saving the rest of the settings can't change or drop them.
    pub fn keep_managed(&mut self, stored: Settings) {
        self.mcp_servers = stored.mcp_servers;
        self.tool_overrides = stored.tool_overrides;
        self.reviewed_tools = stored.reviewed_tools;
        self.reviewed_destinations = stored.reviewed_destinations;
        self.remote_servers = stored.remote_servers;
        self.provider_models = stored.provider_models;
        self.context_sizes = stored.context_sizes;
        self.native_web_search = stored.native_web_search;
        self.models_off = stored.models_off;
        self.models_seen = stored.models_seen;
        // Connect's tool rules and the data rules and consent (ADR-0022) are set by their
        // own commands; a settings save from the screen never changes them.
        self.connect_tools = stored.connect_tools;
        self.data_rules = stored.data_rules;
        self.cloud_consent = stored.cloud_consent;
        self.cloud_consent_asked = stored.cloud_consent_asked;
    }

    pub fn slot(&self, slot_id: &str) -> Option<ModelRef> {
        self.slots.get(slot_id).and_then(|s| s.parse().ok())
    }

    /// The first suitable model fills an empty slot, once (#219). A slot that has a model is
    /// recorded as filled; an empty slot that was never filled gets `only` when it is the one
    /// suitable model. Several (`None`): the slot stays empty and its task asks for a choice.
    /// Returns whether anything changed.
    pub fn fill_slot(&mut self, slot_id: &str, only: Option<String>) -> bool {
        if self.slots.contains_key(slot_id) {
            return self.slots_filled.insert(slot_id.to_owned());
        }
        if self.slots_filled.contains(slot_id) {
            return false;
        }
        let Some(model) = only else { return false };
        self.slots.insert(slot_id.to_owned(), model);
        self.slots_filled.insert(slot_id.to_owned());
        true
    }
}

/// The one model in `suitable`, if there is exactly one.
pub fn only_one(mut suitable: Vec<String>) -> Option<String> {
    suitable.dedup();
    (suitable.len() == 1).then(|| suitable.remove(0))
}

const KEY: &str = "settings";

pub fn load(conn: &Connection) -> Result<Settings> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [KEY],
            |r| r.get(0),
        )
        .optional()?;
    match raw {
        None => Ok(Settings::default()),
        Some(s) => {
            let mut s: Settings = serde_json::from_str(&s)?;
            // Project search has no slot any more (one built-in model, #1667): a saved value is
            // never read, and must not fail the next save as an unknown slot.
            s.slots.remove("embed");
            s.slots_filled.remove("embed");
            Ok(s)
        }
    }
}

pub fn save(conn: &Connection, s: &Settings) -> Result<()> {
    s.validate().map_err(StoreError::Invalid)?;
    conn.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![KEY, serde_json::to_string(s)?, now_ms()],
    )?;
    Ok(())
}

const TOUR_KEY: &str = "tour";

/// Every checklist item of the first-run tour (design: FirstRunGuide). Saving anything else
/// is refused, so the row can't grow with junk.
pub const TOUR_ITEMS: &[&str] = &[
    "get-model",
    "choose-model",
    "first-message",
    "open-artifact",
    "projects",
    "tools",
    "approval",
    "memory",
    "skills",
    "dictate",
    "node",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TourStatus {
    /// Never started (a new install shows the start card; an older one doesn't).
    #[default]
    New,
    Started,
    Finished,
    /// Skipped or stopped; it can be replayed.
    Stopped,
}

/// Where the first-run tour stands. Kept on this computer only, next to the other settings,
/// and removed by "Delete all local data". Nothing about it is sent or counted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TourState {
    pub status: TourStatus,
    /// The checklist items done (ids from [`TOUR_ITEMS`]).
    pub done: BTreeSet<String>,
    /// "Getting started" is hidden from the sidebar.
    pub hidden: bool,
    /// "Getting started" is collapsed to its title.
    pub collapsed: bool,
}

impl TourState {
    fn validate(&self) -> std::result::Result<(), String> {
        match self
            .done
            .iter()
            .find(|id| !TOUR_ITEMS.contains(&id.as_str()))
        {
            Some(id) => Err(format!("`{id}` isn't a step of the tour")),
            None => Ok(()),
        }
    }
}

pub fn load_tour(conn: &Connection) -> Result<TourState> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [TOUR_KEY],
            |r| r.get(0),
        )
        .optional()?;
    match raw {
        None => Ok(TourState::default()),
        Some(s) => Ok(serde_json::from_str(&s)?),
    }
}

pub fn save_tour(conn: &Connection, t: &TourState) -> Result<()> {
    t.validate().map_err(StoreError::Invalid)?;
    conn.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![TOUR_KEY, serde_json::to_string(t)?, now_ms()],
    )?;
    Ok(())
}

const WINDOW_KEY: &str = "window";

/// Where the main window was when the app last closed (#172), if saved and readable.
pub fn load_window(conn: &Connection) -> Result<Option<crate::window_fit::Saved>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [WINDOW_KEY],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.map(|s| serde_json::from_str(&s)).transpose()?)
}

pub fn save_window(conn: &Connection, w: &crate::window_fit::Saved) -> Result<()> {
    conn.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![WINDOW_KEY, serde_json::to_string(w)?, now_ms()],
    )?;
    Ok(())
}

/// Deletes the saved settings ("Delete all local data").
pub fn delete_all(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM app_settings", [])?;
    conn.execute("DELETE FROM app_mcp_secret_ids", [])?;
    conn.execute("DELETE FROM app_mcp_launch_approvals", [])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_suitable_model_fills_an_empty_slot_once() {
        let mut s = Settings::default();
        // Nothing suitable yet: stays empty, and may still be filled later.
        assert!(!s.fill_slot("chat", None));
        assert!(s.slots_filled.is_empty());
        // The first model: saved as the choice.
        assert!(s.fill_slot("chat", Some("local:a".into())));
        assert_eq!(s.slots.get("chat").map(String::as_str), Some("local:a"));
        // A later model never changes it.
        assert!(!s.fill_slot("chat", Some("local:b".into())));
        assert_eq!(s.slots.get("chat").map(String::as_str), Some("local:a"));
        // Cleared by the user: stays empty.
        s.slots.remove("chat");
        assert!(!s.fill_slot("chat", Some("local:b".into())));
        assert!(!s.slots.contains_key("chat"));
        // A slot the user set is recorded, so clearing it later also keeps it empty.
        let mut t = Settings::default();
        t.slots.insert("fast".into(), "local:e".into());
        assert!(t.fill_slot("fast", None));
        t.slots.remove("fast");
        assert!(!t.fill_slot("fast", Some("local:f".into())));
        assert!(!t.slots.contains_key("fast"));
    }

    #[test]
    fn a_saved_project_search_slot_is_dropped_on_load_and_never_blocks_a_save() {
        let c = db();
        c.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES ('settings', ?1, 0)",
            [r#"{"slots":{"chat":"local:a","embed":"local:old"},"slots_filled":["chat","embed"]}"#],
        )
        .unwrap();
        let s = load(&c).unwrap();
        assert_eq!(s.slots.keys().collect::<Vec<_>>(), ["chat"]);
        assert!(!s.slots_filled.contains("embed"));
        save(&c, &s).unwrap();
    }

    #[test]
    fn only_one_suitable_model_counts() {
        assert_eq!(only_one(vec![]), None);
        assert_eq!(only_one(vec!["a".into()]).as_deref(), Some("a"));
        // Several: none is picked; the task asks for a choice.
        assert_eq!(only_one(vec!["a".into(), "b".into()]), None);
    }

    #[test]
    fn filled_slots_round_trip_and_older_settings_load() {
        let mut s = Settings::default();
        assert!(s.fill_slot("chat", Some("local:a".into())));
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), s);
        let old: Settings = serde_json::from_str(r#"{"slots":{"chat":"local:a"}}"#).unwrap();
        assert!(old.slots_filled.is_empty());
    }

    #[test]
    fn the_search_address_round_trips_and_is_left_out_when_unset() {
        let mut s = Settings::default();
        assert!(
            !serde_json::to_string(&s)
                .unwrap()
                .contains("web_search_url")
        );
        s.web_search_url = Some("http://localhost:8080".into());
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(
            back.web_search_url.as_deref(),
            Some("http://localhost:8080")
        );
        let old: Settings = serde_json::from_str(r#"{"slots":{}}"#).unwrap();
        assert_eq!(old.web_search_url, None);
    }

    fn db() -> Connection {
        dn_store::open_in_memory(&[dn_store::MigrationSet::new("app", migrations())]).unwrap()
    }

    #[test]
    fn a_hidden_slot_stays_valid_in_saved_settings() {
        let c = db();
        let mut s = Settings::default();
        s.slots.insert("fast".into(), "local:dev-fake".into());
        save(&c, &s).unwrap();
        assert_eq!(
            load(&c).unwrap().slot("fast").unwrap().to_string(),
            "local:dev-fake"
        );
        assert!(SLOTS.iter().find(|s| s.slot_id == "fast").unwrap().shown);
    }

    #[test]
    fn a_settings_save_keeps_servers_and_tool_choices() {
        let mut stored = Settings {
            mcp_servers: vec![dn_tools::McpServerConfig::http(
                "work",
                "https://mcp.example.test/mcp",
            )],
            ..Default::default()
        };
        stored.tool_overrides.insert(
            "mcp.work.write".into(),
            dn_tools::CapabilityOverride {
                disabled: true,
                ..Default::default()
            },
        );
        stored
            .reviewed_tools
            .insert("work".into(), [("write".into(), "fp".into())].into());
        stored
            .reviewed_destinations
            .insert("work".into(), "h".into());
        stored
            .context_sizes
            .insert("byok:openai:gpt-new".into(), 128_000);
        // What the UI sends: its own fields only, or an edited copy of the stored ones.
        let mut from_ui = Settings {
            ai_notice_seen: true,
            ..Default::default()
        };
        from_ui
            .reviewed_tools
            .insert("work".into(), Default::default());
        from_ui.keep_managed(stored.clone());
        assert!(from_ui.ai_notice_seen);
        assert_eq!(from_ui.mcp_servers, stored.mcp_servers);
        assert_eq!(from_ui.tool_overrides, stored.tool_overrides);
        assert_eq!(from_ui.reviewed_tools, stored.reviewed_tools);
        assert_eq!(from_ui.reviewed_destinations, stored.reviewed_destinations);
        assert_eq!(from_ui.context_sizes, stored.context_sizes);
    }

    #[test]
    fn the_tour_starts_new_keeps_its_state_and_is_deleted_with_everything() {
        let c = db();
        assert_eq!(load_tour(&c).unwrap(), TourState::default());
        assert_eq!(TourState::default().status, TourStatus::New);
        let t = TourState {
            status: TourStatus::Started,
            done: ["get-model".to_owned()].into(),
            hidden: false,
            collapsed: true,
        };
        save_tour(&c, &t).unwrap();
        assert_eq!(load_tour(&c).unwrap(), t);
        // The settings row is separate: saving settings doesn't touch the tour.
        save(&c, &Settings::default()).unwrap();
        assert_eq!(load_tour(&c).unwrap(), t);
        delete_all(&c).unwrap();
        assert_eq!(load_tour(&c).unwrap(), TourState::default());
    }

    #[test]
    fn the_tour_refuses_a_step_it_does_not_have() {
        let c = db();
        let t = TourState {
            done: ["made-up".to_owned()].into(),
            ..Default::default()
        };
        assert!(save_tour(&c, &t).is_err());
        assert_eq!(load_tour(&c).unwrap(), TourState::default());
        // Every id the checklist can hold is accepted.
        let all = TourState {
            done: TOUR_ITEMS.iter().map(|s| (*s).to_owned()).collect(),
            ..Default::default()
        };
        save_tour(&c, &all).unwrap();
    }

    #[test]
    fn defaults_have_telemetry_off_and_no_models() {
        let c = db();
        let s = load(&c).unwrap();
        assert!(!s.telemetry_enabled);
        assert!(!s.ai_notice_seen);
        assert!(!s.check_updates_at_launch, "the launch check is opt-in");
        assert!(!s.launch_check_offered);
        assert!(!s.incognito_intro_seen);
        assert!(s.slots.is_empty());
    }

    #[test]
    fn save_and_load() {
        let c = db();
        let mut s = Settings::default();
        s.slots.insert("chat".into(), "local:dev-fake".into());
        save(&c, &s).unwrap();
        s.telemetry_enabled = true;
        save(&c, &s).unwrap();
        assert_eq!(load(&c).unwrap(), s);
        assert_eq!(
            load(&c).unwrap().slot("chat"),
            Some("local:dev-fake".parse().unwrap())
        );
    }

    #[test]
    fn rejects_bad_slots() {
        let c = db();
        let mut s = Settings::default();
        s.slots.insert("chat".into(), "gpt-4o".into());
        assert!(save(&c, &s).is_err());
        let mut s = Settings::default();
        s.slots.insert("nope".into(), "local:x".into());
        assert!(save(&c, &s).is_err());
    }

    #[test]
    fn the_window_state_round_trips_and_goes_with_delete_all() {
        let c = db();
        assert_eq!(load_window(&c).unwrap(), None);
        let w = crate::window_fit::Saved {
            monitor: Some("DISPLAY1".into()),
            x: 10.0,
            y: 20.0,
            w: 1200.0,
            h: 800.0,
            maximized: true,
            origin: None,
        };
        save_window(&c, &w).unwrap();
        assert_eq!(load_window(&c).unwrap(), Some(w));
        assert_eq!(
            load(&c).unwrap(),
            Settings::default(),
            "separate from the settings"
        );
        delete_all(&c).unwrap();
        assert_eq!(load_window(&c).unwrap(), None);
    }
}
