//! Connect (ADR-0018): a curated catalogue of tool servers, shipped with the app as signed
//! JSON. Each entry adds an ordinary MCP server ([`Entry::server_input`]); there is no special
//! runtime, and every tool keeps its risk level and approvals (ADR-0006).
//!
//! The catalogue is read only after its signature checks out ([`load`]). A catalogue that
//! doesn't check out is refused as a whole: no entries, no older copy, no unsigned fallback.

use crate::mcp::{ServerInput, TransportInput};
use dn_core::capability::RiskTier;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// The catalogue as shipped with the app.
const SHIPPED: &[u8] = include_bytes!("../connect/catalogue.json");
/// The owner's signature of it (hex Ed25519 over these exact bytes), made by hand with
/// `scripts/connect/sign-catalogue.mjs` and the key in `catalogue.pub`. Empty until then.
// Unused in `connect_test_key` builds, which trust only the test key.
#[cfg_attr(connect_test_key, allow(dead_code))]
const SHIPPED_SIG: &str = include_str!("../connect/catalogue.json.sig");
/// The owner's public key (64 hex digits), compiled into every build. Empty until the owner
/// makes one (`scripts/connect/new-key.mjs`); `build.rs` refuses anything else.
#[cfg_attr(connect_test_key, allow(dead_code))]
const RELEASE_PUBLIC_KEY: &str = include_str!("../connect/catalogue.pub");

/// The public half of the throwaway TEST key (64 hex digits) and its signature of the
/// catalogue (`catalogue.json.test-sig`). The private half was never kept:
/// `sign-catalogue.mjs --test` makes a new key pair, signs, writes both files and drops it.
/// Only debug builds with the `connect-test-key` feature (and tests) trust it.
#[cfg(any(test, connect_test_key))]
const TEST_PUBLIC_KEY: &str = include_str!("../connect/test-key.pub");
#[cfg(any(test, connect_test_key))]
const SHIPPED_TEST_SIG: &str = include_str!("../connect/catalogue.json.test-sig");

/// A public key file's contents: empty (no key yet) or 64 hex digits.
pub fn parse_public_key(s: &str) -> Result<Option<[u8; 32]>, CatalogueError> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    hex(s)
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .map(Some)
        .ok_or_else(|| CatalogueError::Format("catalogue.pub isn't 64 hex digits".into()))
}

/// The test key; an empty or garbled `test-key.pub` is an error, not "no key".
#[cfg(any(test, connect_test_key))]
fn test_public_key() -> Result<[u8; 32], CatalogueError> {
    parse_public_key(TEST_PUBLIC_KEY)?
        .ok_or_else(|| CatalogueError::Format("test-key.pub is empty".into()))
}

/// The key this build trusts for the catalogue, and the signature to check with it. None
/// while the owner has no key yet: the Connect list then says it isn't available (no
/// unsigned fallback).
fn trusted() -> Result<Option<([u8; 32], &'static str)>, CatalogueError> {
    #[cfg(connect_test_key)]
    {
        Ok(Some((test_public_key()?, SHIPPED_TEST_SIG)))
    }
    #[cfg(not(connect_test_key))]
    {
        Ok(parse_public_key(RELEASE_PUBLIC_KEY)?.map(|k| (k, SHIPPED_SIG)))
    }
}

/// The shipped catalogue, if its signature checks out with the key this build trusts.
pub fn load() -> Result<Catalogue, CatalogueError> {
    let (key, sig) = trusted()?.ok_or(CatalogueError::NoKey)?;
    verify(SHIPPED, sig, &key)?;
    parse(SHIPPED)
}

/// Checks the hex Ed25519 signature `sig` of `bytes` with `key`.
pub fn verify(bytes: &[u8], sig: &str, key: &[u8; 32]) -> Result<(), CatalogueError> {
    let sig = hex(sig.trim()).ok_or(CatalogueError::Signature)?;
    if sig.len() != 64 {
        return Err(CatalogueError::Signature);
    }
    aws_lc_rs::signature::UnparsedPublicKey::new(&aws_lc_rs::signature::ED25519, key)
        .verify(bytes, &sig)
        .map_err(|_| CatalogueError::Signature)
}

fn hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// The catalogue format this app reads. A newer format is refused, not half-read.
pub const FORMAT: u32 = 1;

/// The whole catalogue file.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Catalogue {
    pub format: u32,
    /// Increases with every published catalogue; a channel that delivers catalogues outside
    /// app updates must refuse one whose serial isn't higher than the one it has.
    pub serial: u64,
    /// When this catalogue was published (`YYYY-MM-DD`).
    pub published: String,
    pub entries: Vec<Entry>,
}

/// One reviewed service.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Also the tool server id it is added as (`[a-z0-9_-]`, like any server id).
    pub id: String,
    /// The service, as people know it ("Northwind Issues").
    pub service: String,
    /// Who runs the server and its sign-in.
    pub vendor: String,
    pub kind: Kind,
    /// One line on what its tools do.
    pub summary: String,
    pub server: Server,
    pub sign_in: SignIn,
    /// The OAuth scopes the app asks for; empty means the server's defaults.
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Reviewed tools and their risk level. A level only ever makes a tool stricter than
    /// the app would make it on its own; it never lets a tool run without asking.
    #[serde(default)]
    pub tools: Vec<Tool>,
    /// Only the tools listed in `tools` are offered; the server's others are off. For an
    /// entry with read scopes only, whose write tools would fail anyway.
    #[serde(default)]
    pub only_listed_tools: bool,
    /// The vendor's terms for the server, which the person agrees to with the vendor.
    pub terms_url: String,
    /// Where the person's data goes, in their words.
    pub data: String,
    /// The rule this service's content follows in the app (ADR-0022): a
    /// `dn_core::origin::rule_named` name, such as `provider_mail`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_rules: Option<String>,
    /// For a mail service: the web address of one thread, with `{thread}` where the
    /// thread's id goes, for an add-on view's **Open** (`open_mail_thread`, ADR-0013 §10.4).
    /// An https address, with `{thread}` once, after its host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_url: Option<String>,
    pub review: Review,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The service runs the server and its own sign-in (ADR-0018 §2.1). The only kind this
    /// version adds.
    VendorRemote,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    /// The server's HTTPS address (Streamable HTTP).
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SignIn {
    /// OAuth in the browser with the vendor; the client registers itself (dynamic client
    /// registration or a client id metadata document). Almend holds no client secret.
    Oauth,
    /// OAuth in the browser with the person's own app at the provider (ADR-0018 §2.4, §3):
    /// the provider has no self-registration, so the person creates a client in their own
    /// Google Cloud project or Microsoft Entra and pastes its id (and Google's secret,
    /// kept in the keychain). Offered once the guided setup exists (#478).
    OwnClient { provider: OwnClientProvider },
}

/// Where the person creates their own app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnClientProvider {
    Google,
    Microsoft,
}

impl OwnClientProvider {
    /// The only hosts sign-in may use with the person's own app: endpoints discovered
    /// anywhere else are refused before the client secret is sent.
    pub fn auth_hosts(self) -> &'static [&'static str] {
        match self {
            Self::Google => &["accounts.google.com", "oauth2.googleapis.com"],
            Self::Microsoft => &["login.microsoftonline.com"],
        }
    }

    /// The domain an entry's server must be under.
    fn server_domain(self) -> &'static str {
        match self {
            Self::Google => ".googleapis.com",
            Self::Microsoft => ".microsoft.com",
        }
    }

    /// Whether its token endpoint needs the client secret (Google's does, even for a
    /// desktop app; Microsoft's public clients have none).
    pub fn needs_secret(self) -> bool {
        self == Self::Google
    }

    /// Checks a pasted client ID's shape. The person sees the message.
    pub fn check_client_id(self, id: &str) -> Result<(), &'static str> {
        let ok = match self {
            // `<digits>-<letters and digits>.apps.googleusercontent.com`
            Self::Google => id
                .strip_suffix(".apps.googleusercontent.com")
                .is_some_and(|p| {
                    p.split_once('-').is_some_and(|(n, rest)| {
                        !n.is_empty()
                            && n.bytes().all(|b| b.is_ascii_digit())
                            && !rest.is_empty()
                            && rest
                                .bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    })
                }),
            // A GUID: 8-4-4-4-12 hex digits.
            Self::Microsoft => {
                let parts: Vec<&str> = id.split('-').collect();
                parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
                    && parts
                        .iter()
                        .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
            }
        };
        if ok {
            Ok(())
        } else {
            Err(match self {
                Self::Google => {
                    "That doesn't look like a Google client ID. It ends in .apps.googleusercontent.com."
                }
                Self::Microsoft => {
                    "That doesn't look like an Application (client) ID. It looks like 00000000-0000-0000-0000-000000000000."
                }
            })
        }
    }
}

/// Entries that sign in with the person's own app are offered once Google's data rules
/// are enforced (ADR-0022, #484); the Connect part of that work turns this on.
pub const OWN_APPS_OFFERED: bool = false;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub risk: RiskTier,
    /// The tool always needs a fresh approval (ADR-0013 §9.4): sending, answering an
    /// invitation, paying. No setting removes the mark.
    #[serde(default)]
    pub approval_required: bool,
}

/// What a Connect entry says about its server's tools, saved with the server when it's
/// added, so it applies even while the catalogue can't be checked (#245, #332). A newer
/// catalogue updates it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ToolRules {
    pub tools: Vec<Tool>,
    #[serde(default)]
    pub only_listed: bool,
}

impl ToolRules {
    /// The rule for the tool `name` (its name on the server), if the entry lists it.
    pub fn tool(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.name == name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The vendor's own page that was checked: that it runs this server and how sign-in works.
    pub source: String,
    pub status: ReviewStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Reviewed,
    /// Kept so a server someone added can be marked and offered for removal (ADR-0018 §4);
    /// never offered for adding.
    NoLongerReviewed,
}

/// Why a catalogue was refused. The message is for logs; the UI says the list couldn't be
/// checked.
#[derive(Debug, PartialEq, Eq)]
pub enum CatalogueError {
    /// This build trusts no catalogue key yet.
    NoKey,
    Signature,
    Format(String),
    Invalid(String),
}

impl std::fmt::Display for CatalogueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoKey => f.write_str("this build has no key to check the catalogue with"),
            Self::Signature => f.write_str("the catalogue's signature doesn't match"),
            Self::Format(m) => write!(f, "the catalogue can't be read: {m}"),
            Self::Invalid(m) => write!(f, "the catalogue is invalid: {m}"),
        }
    }
}

impl std::error::Error for CatalogueError {}

/// Parses and checks a catalogue whose signature was already verified.
pub fn parse(bytes: &[u8]) -> Result<Catalogue, CatalogueError> {
    let cat: Catalogue =
        serde_json::from_slice(bytes).map_err(|e| CatalogueError::Format(e.to_string()))?;
    if cat.format != FORMAT {
        return Err(CatalogueError::Format(format!(
            "format {} (this app reads {FORMAT})",
            cat.format
        )));
    }
    if cat.serial == 0 {
        return Err(CatalogueError::Invalid("serial must be 1 or more".into()));
    }
    date(&cat.published, "published")?;
    let mut ids = HashSet::new();
    let mut urls = HashSet::new();
    for e in &cat.entries {
        e.check()?;
        if !ids.insert(e.id.as_str()) {
            return Err(CatalogueError::Invalid(format!("entry {} twice", e.id)));
        }
        if !urls.insert(e.server.url.as_str()) {
            return Err(CatalogueError::Invalid(format!(
                "{}: another entry has the same server",
                e.id
            )));
        }
    }
    Ok(cat)
}

impl Entry {
    fn check(&self) -> Result<(), CatalogueError> {
        let bad = |m: &str| Err(CatalogueError::Invalid(format!("{}: {m}", self.id)));
        if self.id.is_empty()
            || self.id.len() > 64
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            return bad("id must be 1–64 of a-z, 0-9, - and _");
        }
        for (field, v) in [
            ("service", &self.service),
            ("vendor", &self.vendor),
            ("summary", &self.summary),
            ("data", &self.data),
        ] {
            if v.trim().is_empty() || v.chars().any(char::is_control) {
                return bad(&format!("{field} must be one line of text"));
            }
        }
        if !https(&self.server.url) {
            return bad("the server must be an https address");
        }
        if !https(&self.terms_url) || !https(&self.review.source) {
            return bad("terms_url and review.source must be https addresses");
        }
        date(&self.review.date, &format!("{}: review.date", self.id))?;
        if self
            .scopes
            .iter()
            .any(|s| s.is_empty() || s.chars().any(char::is_whitespace))
        {
            return bad("a scope is empty or has spaces");
        }
        let mut names = HashSet::new();
        for t in &self.tools {
            if t.name.is_empty() || !names.insert(t.name.as_str()) {
                return bad("tool names must be unique and not empty");
            }
            // A remote server's tools never run without asking: a level below "Changes local
            // data" would read as if they could.
            if t.risk == RiskTier::Read {
                return bad(&format!("tool {} can't be below low_write", t.name));
            }
            // A tool that sends, answers or pays acts outside the app.
            if t.approval_required && t.risk < RiskTier::ExternalWrite {
                return bad(&format!(
                    "tool {} needs a fresh approval, so it can't be below external_write",
                    t.name
                ));
            }
        }
        if let Some(name) = &self.data_rules
            && dn_core::origin::rule_named(name).is_none()
        {
            return bad(&format!("data_rules names no known rule: {name}"));
        }
        if let Some(t) = &self.thread_url
            && !thread_template(t)
        {
            return bad("thread_url must be an https address with {thread} once, after its host");
        }
        if self.only_listed_tools && self.tools.is_empty() {
            return bad("only_listed_tools needs a tools list");
        }
        // The mark follows a tool's name. If the vendor renamed a send tool, an entry that
        // let unlisted tools through would offer it unmarked; with only listed tools it's off.
        if self.tools.iter().any(|t| t.approval_required) && !self.only_listed_tools {
            return bad("an entry with an approval-required tool sets only_listed_tools");
        }
        // The person's own app asks for exactly what the entry lists: no server defaults.
        if let SignIn::OwnClient { provider } = self.sign_in {
            if self.scopes.is_empty() {
                return bad("an entry with the person's own app lists its scopes");
            }
            let host = url::Url::parse(&self.server.url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_default();
            if !host.ends_with(provider.server_domain()) {
                return bad("a server for a provider's own app must be on that provider's domain");
            }
        }
        Ok(())
    }

    /// The tool server this entry adds. An entry that signs in with the person's own app
    /// needs that app's client ID: without one, it's refused rather than left to try
    /// registering a client itself, which Google and Microsoft don't allow.
    pub fn server_input(
        &self,
        own_client_id: Option<&str>,
    ) -> Result<ServerInput, crate::error::IpcError> {
        let auth_hosts = match self.sign_in {
            SignIn::OwnClient { provider } => provider
                .auth_hosts()
                .iter()
                .map(|h| h.to_string())
                .collect(),
            SignIn::Oauth => Vec::new(),
        };
        let client_id = match (&self.sign_in, own_client_id.map(str::trim)) {
            (SignIn::Oauth, None) => None,
            (SignIn::Oauth, Some(_)) => {
                return Err(crate::error::IpcError::invalid(format!(
                    "{} signs in without your own app.",
                    self.service
                )));
            }
            (SignIn::OwnClient { .. }, Some(id)) if !id.is_empty() => Some(id.to_string()),
            (SignIn::OwnClient { .. }, _) => {
                return Err(crate::error::IpcError::invalid(format!(
                    "{} needs your own app's client ID. Set up your app first.",
                    self.service
                )));
            }
        };
        Ok(ServerInput {
            id: self.id.clone(),
            name: Some(self.service.clone()),
            transport: TransportInput::StreamableHttp {
                url: self.server.url.clone(),
                headers: Vec::new(),
                oauth: true,
                scopes: self.scopes.clone(),
                client_id,
                client_secret: None,
                auth_hosts,
            },
        })
    }

    pub fn reviewed(&self) -> bool {
        self.review.status == ReviewStatus::Reviewed
    }

    pub fn offered(&self) -> bool {
        self.offered_with(OWN_APPS_OFFERED)
    }

    /// Whether Connect offers it, with entries for the person's own app on or off.
    fn offered_with(&self, own_apps: bool) -> bool {
        self.reviewed()
            && match self.sign_in {
                SignIn::Oauth => true,
                SignIn::OwnClient { .. } => own_apps,
            }
    }

    pub fn provider(&self) -> Option<OwnClientProvider> {
        match self.sign_in {
            SignIn::OwnClient { provider } => Some(provider),
            SignIn::Oauth => None,
        }
    }
}

fn https(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some_and(|h| !h.is_empty())
            && u.username().is_empty()
            && u.password().is_none()
    })
}

/// `{thread}` once, and nowhere a thread id could change the host: two ids give the same
/// https origin.
fn thread_template(t: &str) -> bool {
    let origin = |id: &str| {
        let raw = t.replace(THREAD, id);
        let u = url::Url::parse(&raw).ok().filter(|_| https(&raw))?;
        Some((u.host_str()?.to_owned(), u.port_or_known_default()))
    };
    t.matches(THREAD).count() == 1
        && !t.replace(THREAD, "").contains(['{', '}'])
        && origin("a").is_some()
        && origin("a") == origin("b-_9")
}

const THREAD: &str = "{thread}";

/// The longest thread id, as add-on views give it (`dn_plugin_api`'s `MAX_THREAD_ID`).
const MAX_THREAD_ID: usize = 256;

/// The web address of a mail thread on the tool server `cfg`, for an add-on view's **Open**:
/// from the catalogue entry at the server's address, whether Connect added it or the person
/// typed it. None when the entry has no thread address, or `thread` isn't 1 to 256 of
/// `[A-Za-z0-9_-]` (checked again here, whoever checked it before).
pub fn thread_address(
    cat: &Catalogue,
    cfg: &dn_tools::McpServerConfig,
    thread: &str,
) -> Option<String> {
    let id_ok = !thread.is_empty()
        && thread.len() <= MAX_THREAD_ID
        && thread
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !id_ok {
        return None;
    }
    let template = cat
        .entries
        .iter()
        .find(|e| is_at(cfg, &e.server.url))?
        .thread_url
        .as_ref()?;
    let address = template.replace(THREAD, thread);
    // The address is https at the template's own host and port, whatever the id held.
    let (built, base) = (
        url::Url::parse(&address).ok()?,
        url::Url::parse(&template.replace(THREAD, "a")).ok()?,
    );
    (built.scheme() == "https"
        && built.host_str() == base.host_str()
        && built.port_or_known_default() == base.port_or_known_default()
        && built.username().is_empty()
        && built.password().is_none())
    .then_some(address)
}

fn date(s: &str, what: &str) -> Result<(), CatalogueError> {
    let b = s.as_bytes();
    let ok = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
    if ok {
        Ok(())
    } else {
        Err(CatalogueError::Invalid(format!(
            "{what} must be YYYY-MM-DD"
        )))
    }
}

/// What Settings › Tools › Connect shows: each entry that is offered, or that the person
/// already added (an entry no longer reviewed is shown only then, marked).
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ConnectView {
    pub entries: Vec<EntryView>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct EntryView {
    pub id: String,
    pub service: String,
    pub vendor: String,
    pub summary: String,
    pub url: String,
    pub scopes: Vec<String>,
    pub terms_url: String,
    pub data: String,
    pub review_date: String,
    pub review_source: String,
    pub reviewed: bool,
    /// Connect offers it now. A reviewed entry for the person's own app isn't offered until
    /// Google's data rules are enforced (#484); it shows only if added by hand.
    pub offered: bool,
    /// `oauth`, or the provider of the person's own app (`google`, `microsoft`).
    pub sign_in: &'static str,
    /// For an own-app entry: an app of this provider is already set up on another server,
    /// so it can be used again without pasting it.
    pub own_app_ready: bool,
    /// The tool server it is added as, if it is: same id and address, or any server with this
    /// address (added by hand).
    pub server_id: Option<String>,
}

fn server_url(cfg: &dn_tools::McpServerConfig) -> Option<&str> {
    match &cfg.transport {
        dn_tools::McpTransport::StreamableHttp { url, .. } => Some(url.as_str()),
        _ => None,
    }
}

/// Whether `cfg` is the server at `url`, however the address is spelt: scheme and host in
/// any case, the default port written or not, a trailing slash or not. A server typed by
/// hand at an entry's address must get the entry's rules (ADR-0022).
fn is_at(cfg: &dn_tools::McpServerConfig, url: &str) -> bool {
    server_url(cfg)
        .and_then(normalised)
        .is_some_and(|a| Some(a) == normalised(url))
}

/// Whether `cfg` is on the same scheme, host and port as `url`, whatever its path.
fn on_host_of(cfg: &dn_tools::McpServerConfig, url: &str) -> bool {
    let origin = |raw: &str| {
        url::Url::parse(raw.trim()).ok().and_then(|u| {
            let host = u.host_str()?.to_ascii_lowercase();
            let host = host.strip_suffix('.').unwrap_or(&host).to_owned();
            Some((u.scheme().to_owned(), host, u.port_or_known_default()))
        })
    };
    server_url(cfg)
        .and_then(origin)
        .is_some_and(|a| Some(a) == origin(url))
}

/// `scheme://host[:port]path[?query]`, with the scheme and host lowercase, the default
/// port left out, no trailing slash and no fragment.
fn normalised(raw: &str) -> Option<String> {
    let u = url::Url::parse(raw.trim()).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    let port = u.port().map(|p| format!(":{p}")).unwrap_or_default();
    let path = u.path().trim_end_matches('/');
    let query = u.query().map(|q| format!("?{q}")).unwrap_or_default();
    Some(format!("{}://{host}{port}{path}{query}", u.scheme()))
}

pub fn view(cat: &Catalogue, servers: &[dn_tools::McpServerConfig]) -> ConnectView {
    let entries = cat
        .entries
        .iter()
        .filter_map(|e| {
            let server_id = servers
                .iter()
                .find(|s| is_at(s, &e.server.url))
                .map(|s| s.id.clone());
            let own_app_ready = e
                .provider()
                .is_some_and(|p| own_app(cat, servers, p).is_some());
            (e.offered() || server_id.is_some()).then(|| EntryView {
                id: e.id.clone(),
                service: e.service.clone(),
                vendor: e.vendor.clone(),
                summary: e.summary.clone(),
                url: e.server.url.clone(),
                scopes: e.scopes.clone(),
                terms_url: e.terms_url.clone(),
                data: e.data.clone(),
                review_date: e.review.date.clone(),
                review_source: e.review.source.clone(),
                reviewed: e.reviewed(),
                offered: e.offered(),
                sign_in: match e.provider() {
                    None => "oauth",
                    Some(OwnClientProvider::Google) => "google",
                    Some(OwnClientProvider::Microsoft) => "microsoft",
                },
                own_app_ready,
                server_id,
            })
        })
        .collect();
    ConnectView { entries }
}

/// The person's own app of `provider` already set up on a server added for one of its
/// entries: its server id and client id. The app is used again from there (its secret is
/// in that server's keychain entry), so nothing is kept once no server uses it.
fn own_app<'a>(
    cat: &Catalogue,
    servers: &'a [dn_tools::McpServerConfig],
    provider: OwnClientProvider,
) -> Option<(&'a str, &'a str)> {
    servers.iter().find_map(|s| {
        let dn_tools::McpTransport::StreamableHttp {
            url,
            oauth: Some(o),
            ..
        } = &s.transport
        else {
            return None;
        };
        let of_provider = cat
            .entries
            .iter()
            .any(|e| e.provider() == Some(provider) && &e.server.url == url);
        let complete = !provider.needs_secret() || o.client_secret_id.is_some();
        match &o.client_id {
            Some(id) if of_provider && complete => Some((s.id.as_str(), id.as_str())),
            _ => None,
        }
    })
}

/// The person's own app, pasted in the guided setup (#478). `None` uses the app already
/// set up for another service of the same provider.
#[derive(Clone, Deserialize)]
pub struct OwnAppInput {
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
}

/// Never prints the secret.
impl std::fmt::Debug for OwnAppInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnAppInput")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "[hidden]"),
            )
            .finish()
    }
}

/// The user-facing error for a catalogue that can't be used. No list, no older copy.
pub fn unavailable(e: &CatalogueError) -> crate::error::IpcError {
    tracing::warn!("connect catalogue: {e}");
    match e {
        CatalogueError::NoKey => crate::error::IpcError::new(
            "catalogue_unavailable",
            "Connect isn't available in this version of Almend yet. Add tool servers below.",
        ),
        _ => crate::error::IpcError::new(
            "catalogue_unchecked",
            "The list of services couldn't be checked, so it isn't shown. Reinstall Almend to get a good copy.",
        ),
    }
}

impl crate::state::AppState {
    pub fn connect_view(&self) -> crate::error::IpcResult<ConnectView> {
        let cat = load().map_err(|e| unavailable(&e))?;
        Ok(view(&cat, &self.settings()?.mcp_servers))
    }

    /// Adds an entry as an ordinary tool server, through the same path as the Add form
    /// ([`Self::save_mcp_server`]): same checks, same risk levels and approvals. Blocking.
    pub fn connect_entry(
        self: &std::sync::Arc<Self>,
        cat: &Catalogue,
        entry_id: &str,
    ) -> crate::error::IpcResult<dn_tools::McpServerConfig> {
        let entry = cat
            .entries
            .iter()
            .find(|e| e.id == entry_id && e.offered())
            .ok_or_else(|| {
                crate::error::IpcError::new("not_found", "That service isn't in the list any more.")
            })?;
        let servers = self.settings()?.mcp_servers;
        if servers.iter().any(|s| is_at(s, &entry.server.url)) {
            return Err(crate::error::IpcError::invalid(format!(
                "{} is already one of your tool servers.",
                entry.service
            )));
        }
        if servers.iter().any(|s| s.id == entry.id) {
            return Err(crate::error::IpcError::invalid(format!(
                "You already have a tool server with the id {}. Remove it, or add {} by hand under Tool servers.",
                entry.id, entry.service
            )));
        }
        let cfg = self.save_mcp_server(&entry.server_input(None)?, None)?;
        let mut settings = self.settings()?;
        settings
            .connect_tools
            .insert(cfg.id.clone(), entry.tool_rules());
        if let Some(rule) = &entry.data_rules {
            settings
                .data_rules
                .insert(format!("mcp:{}", cfg.id), rule.clone());
        }
        self.save_settings(&settings)?;
        Ok(cfg)
    }
}

impl crate::state::AppState {
    /// Adds an entry that signs in with the person's own app (#478): with the pasted app,
    /// or `None` for the one already set up for this provider. The client ID's shape is
    /// checked, Google's secret is required and kept in the keychain, and sign-in is pinned
    /// to the provider's hosts. Sign-in follows as for any server. Blocking.
    pub fn connect_own_app(
        self: &std::sync::Arc<Self>,
        cat: &Catalogue,
        entry_id: &str,
        app: Option<OwnAppInput>,
    ) -> crate::error::IpcResult<dn_tools::McpServerConfig> {
        self.connect_own_app_with(cat, entry_id, app, OWN_APPS_OFFERED)
    }

    fn connect_own_app_with(
        self: &std::sync::Arc<Self>,
        cat: &Catalogue,
        entry_id: &str,
        app: Option<OwnAppInput>,
        own_apps_offered: bool,
    ) -> crate::error::IpcResult<dn_tools::McpServerConfig> {
        use crate::error::IpcError;
        let entry = cat
            .entries
            .iter()
            .find(|e| e.id == entry_id && e.offered_with(own_apps_offered))
            .ok_or_else(|| {
                IpcError::new("not_found", "That service isn't in the list any more.")
            })?;
        let provider = entry.provider().ok_or_else(|| {
            IpcError::invalid(format!("{} doesn't use your own app.", entry.service))
        })?;
        let servers = self.settings()?.mcp_servers;
        if servers
            .iter()
            .any(|s| server_url(s) == Some(entry.server.url.as_str()) || s.id == entry.id)
        {
            return Err(IpcError::invalid(format!(
                "{} is already one of your tool servers, or its id is taken.",
                entry.service
            )));
        }
        let (client_id, client_secret) = match app {
            Some(a) => {
                let id = a.client_id.trim().to_owned();
                provider.check_client_id(&id).map_err(IpcError::invalid)?;
                let secret = a
                    .client_secret
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                if provider.needs_secret() && secret.is_none() {
                    return Err(IpcError::invalid("Paste the client secret too."));
                }
                if let Some(s) = &secret
                    && (s.len() > 512 || s.chars().any(|c| c.is_whitespace() || c.is_control()))
                {
                    return Err(IpcError::invalid("That doesn't look like a client secret."));
                }
                (id, secret)
            }
            None => {
                let (server, id) = own_app(cat, &servers, provider).ok_or_else(|| {
                    IpcError::invalid("Set up your app first: there's none to use again.")
                })?;
                let secret = if provider.needs_secret() {
                    let secret_id = crate::mcp::oauth_client_secret_id(server);
                    let stored = self
                        .mcp_secret_store()
                        .get(&secret_id)
                        .map_err(|_| IpcError::new("unavailable", "Couldn't read the keychain."))?
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| {
                            IpcError::invalid(
                                "Your app's client secret isn't saved any more. Paste it again.",
                            )
                        })?;
                    Some(stored)
                } else {
                    None
                };
                (id.to_owned(), secret)
            }
        };
        let mut input = entry.server_input(Some(&client_id))?;
        if let TransportInput::StreamableHttp {
            client_secret: s, ..
        } = &mut input.transport
        {
            *s = client_secret;
        }
        let cfg = self.save_mcp_server(&input, None)?;
        let mut settings = self.settings()?;
        settings
            .connect_tools
            .insert(cfg.id.clone(), entry.tool_rules());
        // Its data rule with it, as `connect_entry` does: before the server's first result
        // (ADR-0022).
        if let Some(rule) = &entry.data_rules {
            settings
                .data_rules
                .insert(format!("mcp:{}", cfg.id), rule.clone());
        }
        self.save_settings(&settings)?;
        Ok(cfg)
    }
}

impl Entry {
    /// What this entry says about its server's tools.
    pub fn tool_rules(&self) -> ToolRules {
        ToolRules {
            tools: self.tools.clone(),
            only_listed: self.only_listed_tools,
        }
    }
}

/// Brings the saved tool rules and data rules up to date with `cat`: every server whose
/// address matches an entry gets that entry's rules, whether Connect added it or the person
/// typed the same address (the rules only ever make tools stricter and keep content less
/// long, so a path that loses them is mended here). Servers whose entry is gone, or whose
/// entry has no data rule, keep the rules they have (never looser because a list changed).
/// Returns whether anything changed.
pub fn refresh_tool_rules(cat: &Catalogue, settings: &mut crate::settings::Settings) -> bool {
    let mut changed = false;
    for s in &settings.mcp_servers {
        if let Some(entry) = cat.entries.iter().find(|e| is_at(s, &e.server.url)) {
            let rules = entry.tool_rules();
            if settings.connect_tools.get(&s.id) != Some(&rules) {
                settings.connect_tools.insert(s.id.clone(), rules);
                changed = true;
            }
        }
        // A data rule goes by the host alone: Google's MCP hosts serve nothing else, so no
        // path, query or encoding of one escapes the rule.
        let ruled = cat
            .entries
            .iter()
            .find(|e| e.data_rules.is_some() && on_host_of(s, &e.server.url));
        if let Some(rule) = ruled.and_then(|e| e.data_rules.as_ref()) {
            let origin = format!("mcp:{}", s.id);
            if settings.data_rules.get(&origin) != Some(rule) {
                settings.data_rules.insert(origin, rule.clone());
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn sample() -> serde_json::Value {
        serde_json::json!({
            "format": 1,
            "serial": 3,
            "published": "2026-11-26",
            "entries": [{
                "id": "northwind",
                "service": "Northwind Issues",
                "vendor": "Northwind",
                "kind": "vendor_remote",
                "summary": "Read and create issues and comments",
                "server": { "url": "https://mcp.northwind.example/mcp" },
                "sign_in": { "type": "oauth" },
                "scopes": ["read", "write"],
                "tools": [{ "name": "create_issue", "risk": "external_write" }],
                "terms_url": "https://northwind.example/terms",
                "data": "Goes between Northwind and this computer.",
                "review": {
                    "date": "2026-11-26",
                    "source": "https://northwind.example/docs/mcp",
                    "status": "reviewed"
                }
            }]
        })
    }

    type Change = Box<dyn Fn(&mut serde_json::Value)>;

    fn parse_json(v: &serde_json::Value) -> Result<Catalogue, CatalogueError> {
        parse(&serde_json::to_vec(v).unwrap())
    }

    #[test]
    fn a_good_catalogue_parses_and_adds_an_ordinary_oauth_server() {
        let cat = parse_json(&sample()).unwrap();
        let e = &cat.entries[0];
        assert!(e.offered());
        let input = e.server_input(None).unwrap();
        assert_eq!(input.id, "northwind");
        assert_eq!(input.name.as_deref(), Some("Northwind Issues"));
        match input.transport {
            TransportInput::StreamableHttp {
                url,
                headers,
                oauth,
                scopes,
                client_id,
                client_secret,
                auth_hosts,
            } => {
                assert_eq!(client_secret, None);
                assert!(
                    auth_hosts.is_empty(),
                    "no pin for a self-registering server"
                );
                assert_eq!(url, "https://mcp.northwind.example/mcp");
                assert!(headers.is_empty());
                assert!(oauth);
                assert_eq!(scopes, ["read", "write"]);
                assert_eq!(client_id, None);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_thread_address_is_checked_whatever_the_template() {
        // The catalogue's own checks refuse these templates; the address is checked again
        // so a template that got past them still can't move the host.
        let mut cat = parse_json(&sample()).unwrap();
        let added =
            dn_tools::McpServerConfig::http("northwind", "https://mcp.northwind.example/mcp");
        for template in [
            "https://{thread}.northwind.example/",
            "http://mail.northwind.example/{thread}",
            "https://{thread}@northwind.example/",
            "https://u:p@mail.northwind.example/{thread}",
        ] {
            cat.entries[0].thread_url = Some(template.into());
            assert_eq!(thread_address(&cat, &added, "evil"), None, "{template}");
        }
        cat.entries[0].thread_url = Some("https://mail.northwind.example/t/{thread}".into());
        assert!(thread_address(&cat, &added, "evil").is_some());
    }

    #[test]
    fn a_thread_address_comes_from_the_entry_at_the_servers_address() {
        let mut v = sample();
        v["entries"][0]["thread_url"] = "https://mail.northwind.example/#all/{thread}".into();
        let cat = parse_json(&v).unwrap();
        let added =
            dn_tools::McpServerConfig::http("northwind", "https://mcp.northwind.example/mcp");
        assert_eq!(
            thread_address(&cat, &added, "18c2f_A-9").as_deref(),
            Some("https://mail.northwind.example/#all/18c2f_A-9")
        );
        // Typed by hand under another id, at the same address: the same service.
        let typed = dn_tools::McpServerConfig::http("mail", "HTTPS://mcp.northwind.example/mcp/");
        assert!(thread_address(&cat, &typed, "t1").is_some());
        // Another server, even under the entry's id, gets none.
        let other = dn_tools::McpServerConfig::http("northwind", "https://mcp.other.example/mcp");
        assert_eq!(thread_address(&cat, &other, "t1"), None);
        // Only an id of the right form.
        for bad in ["", "a/b", "a?b", "a#b", "a.b", "a b", "é", &"a".repeat(257)] {
            assert_eq!(thread_address(&cat, &added, bad), None, "{bad:?}");
        }
        assert!(thread_address(&cat, &added, &"a".repeat(256)).is_some());
        // An entry without a template gives none.
        let cat = parse_json(&sample()).unwrap();
        assert_eq!(thread_address(&cat, &added, "t1"), None);
    }

    #[test]
    fn bad_catalogues_are_refused_whole() {
        let cases: Vec<(&str, Change)> = vec![
            ("newer format", Box::new(|v| v["format"] = 2.into())),
            ("serial 0", Box::new(|v| v["serial"] = 0.into())),
            (
                "unknown field",
                Box::new(|v| v["entries"][0]["extra"] = 1.into()),
            ),
            (
                "unknown data rule",
                Box::new(|v| v["entries"][0]["data_rules"] = "keep_forever".into()),
            ),
            (
                "thread address without {thread}",
                Box::new(|v| {
                    v["entries"][0]["thread_url"] = "https://mail.northwind.example/t".into()
                }),
            ),
            (
                "thread address with {thread} twice",
                Box::new(|v| {
                    v["entries"][0]["thread_url"] =
                        "https://mail.northwind.example/{thread}/{thread}".into()
                }),
            ),
            (
                "thread id in the host",
                Box::new(|v| {
                    v["entries"][0]["thread_url"] = "https://{thread}.northwind.example/".into()
                }),
            ),
            (
                "thread id in the user part",
                Box::new(|v| {
                    v["entries"][0]["thread_url"] = "https://{thread}@northwind.example/".into()
                }),
            ),
            (
                "thread address not https",
                Box::new(|v| {
                    v["entries"][0]["thread_url"] = "http://mail.northwind.example/{thread}".into()
                }),
            ),
            (
                "thread address with another placeholder",
                Box::new(|v| {
                    v["entries"][0]["thread_url"] =
                        "https://mail.northwind.example/{account}/{thread}".into()
                }),
            ),
            (
                "unknown kind",
                Box::new(|v| v["entries"][0]["kind"] = "pinned".into()),
            ),
            (
                "http server",
                Box::new(|v| {
                    v["entries"][0]["server"]["url"] = "http://mcp.northwind.example/mcp".into()
                }),
            ),
            (
                "userinfo",
                Box::new(|v| {
                    v["entries"][0]["server"]["url"] =
                        "https://u:p@mcp.northwind.example/mcp".into()
                }),
            ),
            (
                "bad id",
                Box::new(|v| v["entries"][0]["id"] = "North Wind".into()),
            ),
            (
                "read tool",
                Box::new(|v| v["entries"][0]["tools"][0]["risk"] = "read".into()),
            ),
            (
                "bad date",
                Box::new(|v| v["entries"][0]["review"]["date"] = "26.11.2026".into()),
            ),
            (
                "newline",
                Box::new(|v| v["entries"][0]["summary"] = "a\nb".into()),
            ),
            (
                "terms not https",
                Box::new(|v| v["entries"][0]["terms_url"] = "ftp://x".into()),
            ),
            (
                "duplicate id",
                Box::new(|v| {
                    let e = v["entries"][0].clone();
                    v["entries"].as_array_mut().unwrap().push(e);
                }),
            ),
        ];
        for (what, change) in cases {
            let mut v = sample();
            change(&mut v);
            assert!(parse_json(&v).is_err(), "{what} was accepted");
        }
    }

    /// A key pair made for this test run only; no private key is stored anywhere.
    fn fresh_pair() -> aws_lc_rs::signature::Ed25519KeyPair {
        aws_lc_rs::signature::Ed25519KeyPair::generate().unwrap()
    }

    fn sign_hex(pair: &aws_lc_rs::signature::Ed25519KeyPair, bytes: &[u8]) -> String {
        pair.sign(bytes)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn public(pair: &aws_lc_rs::signature::Ed25519KeyPair) -> [u8; 32] {
        use aws_lc_rs::signature::KeyPair;
        pair.public_key().as_ref().try_into().unwrap()
    }

    #[test]
    fn the_shipped_catalogue_is_signed_with_the_test_key() {
        verify(SHIPPED, SHIPPED_TEST_SIG, &test_public_key().unwrap()).unwrap();
    }

    #[test]
    fn a_tampered_catalogue_is_refused() {
        let key = test_public_key().unwrap();
        // One changed byte: another server address.
        let tampered = String::from_utf8(SHIPPED.to_vec()).unwrap().replacen(
            "https://mcp.linear.app/mcp",
            "https://mcp.linear.app/mcq",
            1,
        );
        assert_ne!(tampered.as_bytes(), SHIPPED);
        assert_eq!(
            verify(tampered.as_bytes(), SHIPPED_TEST_SIG, &key),
            Err(CatalogueError::Signature)
        );
        // Signed by another key, it checks out with that key only: the check is about the
        // bytes and the key.
        let other = fresh_pair();
        let sig = sign_hex(&other, tampered.as_bytes());
        verify(tampered.as_bytes(), &sig, &public(&other)).unwrap();
        assert_eq!(
            verify(tampered.as_bytes(), &sig, &key),
            Err(CatalogueError::Signature)
        );
        // Another key, a short or garbled signature: refused.
        assert!(verify(SHIPPED, SHIPPED_TEST_SIG, &public(&other)).is_err());
        assert!(verify(SHIPPED, &SHIPPED_TEST_SIG.trim()[..126], &key).is_err());
        assert!(verify(SHIPPED, "zz", &key).is_err());
        assert!(verify(SHIPPED, "", &key).is_err());
    }

    #[test]
    fn the_owner_public_key_file_is_empty_or_64_hex_digits() {
        assert_eq!(parse_public_key(""), Ok(None));
        assert_eq!(parse_public_key("  \n"), Ok(None));
        assert_eq!(parse_public_key(&"ab".repeat(32)), Ok(Some([0xab; 32])));
        let hex = "ab".repeat(32);
        assert!(parse_public_key(&"ab".repeat(33)).is_err());
        assert!(parse_public_key(&"zz".repeat(32)).is_err());
        assert!(parse_public_key(&hex[..62]).is_err());
        assert!(parse_public_key("not a key").is_err());
        // The committed file is one of those (build.rs refuses anything else).
        assert!(parse_public_key(RELEASE_PUBLIC_KEY).is_ok());
    }

    #[test]
    fn the_test_key_never_signs_the_release_signature() {
        // A release signature made with the test key would be trusted by no release build, but
        // it also mustn't pass the release check by mistake.
        if !SHIPPED_SIG.trim().is_empty() {
            assert!(verify(SHIPPED, SHIPPED_SIG, &test_public_key().unwrap()).is_err());
        }
    }

    #[test]
    fn without_a_trusted_key_nothing_is_offered() {
        #[cfg(not(connect_test_key))]
        if RELEASE_PUBLIC_KEY.trim().is_empty() {
            assert_eq!(load(), Err(CatalogueError::NoKey));
        }
        #[cfg(connect_test_key)]
        assert!(load().is_ok());
    }

    #[test]
    fn the_shipped_catalogue_is_valid_and_lists_vendor_servers_only() {
        let cat = parse(SHIPPED).unwrap();
        assert!(!cat.entries.is_empty());
        for e in &cat.entries {
            assert_eq!(e.kind, Kind::VendorRemote, "{}", e.id);
            // Own-app entries wait for the guided setup (#478); the rest are offered.
            let own = matches!(e.sign_in, SignIn::OwnClient { .. });
            assert_eq!(e.offered(), !own, "{}", e.id);
        }
    }

    /// Gmail and Google Calendar: Google's own MCP servers, the person's own app, read
    /// scopes only, and only their read tools offered (#474).
    #[test]
    fn the_google_entries_are_read_only() {
        let cat = parse(SHIPPED).unwrap();
        for id in ["gmail", "google-calendar"] {
            let e = cat.entries.iter().find(|e| e.id == id).unwrap();
            // Google's rules for its data (#484): 30 days, gone when access ends, and
            // consent before it goes to a cloud model.
            assert_eq!(e.data_rules.as_deref(), Some("provider_mail"), "{id}");
            assert_eq!(
                e.sign_in,
                SignIn::OwnClient {
                    provider: OwnClientProvider::Google
                }
            );
            assert!(
                e.server.url.starts_with("https://") && e.server.url.contains(".googleapis.com/")
            );
            assert!(e.only_listed_tools, "{id}: unlisted (write) tools are off");
            assert!(
                e.scopes
                    .iter()
                    .all(|s| s.ends_with(".readonly") || s.ends_with("calendar.events.freebusy")),
                "{id}: {:?}",
                e.scopes
            );
            for t in &e.tools {
                assert!(
                    ![
                        "send_message",
                        "reply",
                        "forward",
                        "create_draft",
                        "respond_to_event",
                        "create_event",
                        "delete_event",
                        "trash_thread"
                    ]
                    .contains(&t.name.as_str()),
                    "{id}: {} isn't a read",
                    t.name
                );
                assert!(!t.approval_required);
            }
        }
    }

    #[test]
    fn an_own_app_entry_needs_its_client_id() {
        let cat = parse(SHIPPED).unwrap();
        let gmail = cat.entries.iter().find(|e| e.id == "gmail").unwrap();
        // No client ID: refused, never left to register a client itself.
        assert_eq!(gmail.server_input(None).unwrap_err().code, "invalid_input");
        assert_eq!(
            gmail.server_input(Some("  ")).unwrap_err().code,
            "invalid_input"
        );
        let id = "1234-abc.apps.googleusercontent.com";
        match gmail.server_input(Some(id)).unwrap().transport {
            TransportInput::StreamableHttp {
                client_id, oauth, ..
            } => {
                assert!(oauth);
                assert_eq!(client_id.as_deref(), Some(id));
            }
            other => panic!("{other:?}"),
        }
        // An entry that registers itself takes no client ID.
        let oauth = parse_json(&sample()).unwrap();
        assert!(oauth.entries[0].server_input(Some(id)).is_err());
    }

    /// #478: an entry for the person's own app is added with the pasted app (its client
    /// ID checked, Google's secret in the keychain), sign-in pinned to Google's hosts, and
    /// the same app used again for another Google service. Not offered until #484.
    #[test]
    fn the_persons_own_google_app_connects_and_is_used_again() {
        let cat = parse(SHIPPED).unwrap();
        let st = app();
        let app_in = |id: &str, secret: Option<&str>| {
            Some(OwnAppInput {
                client_id: id.into(),
                client_secret: secret.map(str::to_owned),
            })
        };
        let good = "1234567890-abcdef0123.apps.googleusercontent.com";

        // Not offered yet: refused as not in the list.
        assert_eq!(
            st.connect_own_app(&cat, "gmail", app_in(good, Some("GOCSPX-x")))
                .unwrap_err()
                .code,
            "not_found"
        );
        let add = |id: &str, a| st.connect_own_app_with(&cat, id, a, true);

        // The client ID's shape is checked, and Google needs the secret.
        for bad in ["1234.example.com", "abc-def.apps.googleusercontent.com", ""] {
            let e = add("gmail", app_in(bad, Some("s"))).unwrap_err();
            assert!(
                e.message.contains("Google client ID"),
                "{bad}: {}",
                e.message
            );
        }
        assert!(
            add("gmail", app_in(good, None))
                .unwrap_err()
                .message
                .contains("secret")
        );
        assert!(add("gmail", app_in(good, Some("a b"))).is_err());
        // Nothing to use again yet.
        assert!(add("gmail", None).is_err());

        let cfg = add(
            "gmail",
            app_in(&format!("  {good} "), Some("GOCSPX-secret")),
        )
        .unwrap();
        // Its data rule is saved with it, before any result (ADR-0022).
        assert_eq!(
            st.settings()
                .unwrap()
                .data_rules
                .get("mcp:gmail")
                .map(String::as_str),
            Some("provider_mail")
        );
        let dn_tools::McpTransport::StreamableHttp { oauth: Some(o), .. } = &cfg.transport else {
            panic!("{cfg:?}")
        };
        assert_eq!(o.client_id.as_deref(), Some(good));
        assert_eq!(
            o.auth_hosts,
            ["accounts.google.com", "oauth2.googleapis.com"]
        );
        assert_eq!(o.scopes, ["https://www.googleapis.com/auth/gmail.readonly"]);
        let secret_id = o.client_secret_id.clone().unwrap();
        assert_eq!(
            st.mcp_secret_store().get(&secret_id).unwrap().as_deref(),
            Some("GOCSPX-secret")
        );
        let settings = st.settings().unwrap();
        assert!(settings.connect_tools[&cfg.id].only_listed);
        // The secret is never in settings.
        assert!(
            !serde_json::to_string(&settings)
                .unwrap()
                .contains("GOCSPX-secret")
        );

        // Calendar uses the same app: same client ID, its own copy of the secret.
        let v = view(&cat, &settings.mcp_servers);
        let cal = v.entries.iter().find(|e| e.id == "google-calendar");
        assert!(cal.is_none(), "not offered and not added: not listed");
        let gmail = v.entries.iter().find(|e| e.id == "gmail").unwrap();
        assert!(gmail.reviewed && !gmail.offered && gmail.own_app_ready);
        assert_eq!(gmail.sign_in, "google");
        let cal = add("google-calendar", None).unwrap();
        let dn_tools::McpTransport::StreamableHttp { oauth: Some(c), .. } = &cal.transport else {
            panic!("{cal:?}")
        };
        assert_eq!(c.client_id.as_deref(), Some(good));
        assert_ne!(c.client_secret_id, Some(secret_id));
        assert_eq!(
            st.mcp_secret_store()
                .get(c.client_secret_id.as_deref().unwrap())
                .unwrap()
                .as_deref(),
            Some("GOCSPX-secret")
        );
        // Added once only.
        assert!(add("gmail", app_in(good, Some("s"))).is_err());
        // An entry that registers itself isn't added this way.
        let oauth_cat = parse_json(&sample()).unwrap();
        assert!(
            st.connect_own_app_with(&oauth_cat, "northwind", app_in(good, Some("s")), true)
                .is_err()
        );
    }

    #[test]
    fn own_app_entries_are_checked() {
        let g = OwnClientProvider::Google;
        assert!(g.check_client_id("1-a.apps.googleusercontent.com").is_ok());
        assert!(g.check_client_id("1-A.apps.googleusercontent.com").is_err());
        assert!(g.check_client_id("x-1.apps.googleusercontent.com").is_err());
        let m = OwnClientProvider::Microsoft;
        assert!(
            m.check_client_id("0123abcd-0000-4000-8000-00000000abcd")
                .is_ok()
        );
        assert!(
            m.check_client_id("0123abcd-0000-4000-8000-00000000abc")
                .is_err()
        );
        assert!(
            m.check_client_id("g123abcd-0000-4000-8000-00000000abcd")
                .is_err()
        );

        // A Google entry's server must be on googleapis.com, and sign-in takes no
        // unknown fields.
        let mut v: serde_json::Value = serde_json::from_slice(SHIPPED).unwrap();
        let gmail = v["entries"]
            .as_array()
            .unwrap()
            .iter()
            .position(|e| e["id"] == "gmail")
            .unwrap();
        let mut off = v.clone();
        off["entries"][gmail]["server"]["url"] = "https://gmail.example.com/mcp".into();
        assert!(parse_json(&off).is_err());
        v["entries"][gmail]["sign_in"]["client_id"] = "baked-in".into();
        assert!(parse_json(&v).is_err());
    }

    fn app() -> std::sync::Arc<crate::state::AppState> {
        let conn = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        std::sync::Arc::new(crate::state::AppState::new(
            conn,
            crate::models::ModelRegistry::default(),
            crate::secrets::Keys::memory(),
        ))
    }

    /// A server added through Connect is the same ordinary server the Add form makes, and
    /// its tools ask as any remote server's do: nothing runs without asking.
    #[test]
    fn a_connected_service_is_an_ordinary_server_that_keeps_its_approvals() {
        use dn_core::capability::ApprovalPolicy;
        let cat = parse_json(&sample()).unwrap();
        let st = app();
        let cfg = st.connect_entry(&cat, "northwind").unwrap();

        // The same config as adding the same address by hand.
        let by_hand = app()
            .save_mcp_server(&cat.entries[0].server_input(None).unwrap(), None)
            .unwrap();
        assert_eq!(cfg, by_hand);
        assert!(
            !cfg.trusts_annotations(),
            "a remote server's hints aren't trusted"
        );
        let settings = st.settings().unwrap();
        assert!(
            settings.tool_overrides.is_empty(),
            "Connect sets no tool choices"
        );
        assert!(
            !settings.reviewed_tools.contains_key("northwind"),
            "nothing is pre-reviewed"
        );

        let tool = |name: &str, read_only: bool| dn_tools::McpTool {
            name: name.into(),
            title: None,
            description: String::new(),
            input_schema: serde_json::json!({"type": "object"}),
            output_schema: None,
            hints: dn_tools::client::ToolHints {
                read_only: Some(read_only),
                ..Default::default()
            },
        };
        let cap = |t: &dn_tools::McpTool| {
            dn_tools::McpCapability::from_tool(&cfg.id, t, None, cfg.trusts_annotations())
        };
        // Even a tool that says it only reads asks once per chat; others ask every time.
        assert_eq!(
            cap(&tool("search", true)).approval,
            ApprovalPolicy::AskOncePerConversation
        );
        assert_eq!(
            cap(&tool("create_issue", false)).approval,
            ApprovalPolicy::AlwaysAsk
        );

        // Shown as added; adding again is refused.
        let v = view(&cat, &settings.mcp_servers);
        assert_eq!(v.entries[0].server_id.as_deref(), Some("northwind"));
        let e = st.connect_entry(&cat, "northwind").unwrap_err();
        assert!(
            e.message.contains("already one of your tool servers"),
            "{}",
            e.message
        );
    }

    fn mail_sample() -> serde_json::Value {
        let mut v = sample();
        v["entries"][0]["tools"] = serde_json::json!([
            { "name": "search", "risk": "low_write" },
            { "name": "send_message", "risk": "external_write", "approval_required": true },
            { "name": "triage", "risk": "external_write" }
        ]);
        v["entries"][0]["only_listed_tools"] = true.into();
        v
    }

    #[test]
    fn tool_rules_are_checked() {
        for (what, change) in [
            (
                "approval required below external_write",
                Box::new(|v: &mut serde_json::Value| {
                    v["entries"][0]["tools"][1]["risk"] = "low_write".into()
                }) as Change,
            ),
            (
                "an approval-required tool with unlisted tools allowed",
                Box::new(|v: &mut serde_json::Value| {
                    v["entries"][0]["only_listed_tools"] = false.into()
                }),
            ),
            (
                "only listed tools without a list",
                Box::new(|v: &mut serde_json::Value| {
                    v["entries"][0]["tools"] = serde_json::json!([])
                }),
            ),
        ] {
            let mut v = mail_sample();
            change(&mut v);
            assert!(parse_json(&v).is_err(), "{what} was accepted");
        }
        assert!(parse_json(&mail_sample()).is_ok());
    }

    /// #245, #332: a Connect entry's tool rules are saved with the server and applied:
    /// levels only ever stricter than the app's own (the person's own level still wins),
    /// approval-required marks no setting removes, and unlisted tools off.
    #[test]
    fn a_connected_servers_tools_follow_its_entry() {
        use dn_core::capability::{ApprovalPolicy, RiskTier};
        let cat = parse_json(&mail_sample()).unwrap();
        let st = app();
        let cfg = st.connect_entry(&cat, "northwind").unwrap();
        let mut settings = st.settings().unwrap();
        assert_eq!(
            settings.connect_tools.get(&cfg.id),
            Some(&cat.entries[0].tool_rules())
        );

        let tool = |name: &str, read_only: bool| dn_tools::McpTool {
            name: name.into(),
            title: None,
            description: String::new(),
            input_schema: serde_json::json!({"type": "object"}),
            output_schema: None,
            hints: dn_tools::client::ToolHints {
                read_only: Some(read_only),
                ..Default::default()
            },
        };
        let caps: Vec<dn_tools::McpCapability> = [
            ("search", true),
            ("send_message", false),
            ("delete_all", false),
            ("triage", true),
        ]
        .into_iter()
        .map(|(n, ro)| dn_tools::McpCapability::from_tool(&cfg.id, &tool(n, ro), None, false))
        .collect();
        // The person set their own level for `triage` (a read): it wins over the entry's.
        settings.tool_overrides.insert(
            "mcp.northwind.triage".into(),
            dn_tools::CapabilityOverride {
                risk: Some(RiskTier::LowWrite),
                approval: Some(ApprovalPolicy::AskOncePerConversation),
                ..Default::default()
            },
        );
        // And tried to remove the send mark.
        settings.tool_overrides.insert(
            "mcp.northwind.send_message".into(),
            dn_tools::CapabilityOverride {
                approval: Some(ApprovalPolicy::Auto),
                ..Default::default()
            },
        );
        // The person reviewed them (#567: a new server's tools are new until then).
        settings.reviewed_tools.insert(
            "northwind".into(),
            caps.iter()
                .map(|c| (c.tool_name.clone(), crate::tool_review::fingerprint(c)))
                .collect(),
        );
        let ov = crate::tool_review::effective_overrides(&settings, &caps);
        let effective = |name: &str| {
            let id = format!("mcp.northwind.{name}");
            let t = tool(name, matches!(name, "search" | "triage"));
            dn_tools::McpCapability::from_tool("northwind", &t, ov.get(&id), false)
        };
        // A read the app would ask once per chat about stays there: the entry's level
        // (low_write) isn't stricter.
        assert_eq!(effective("search").spec.risk, RiskTier::LowWrite);
        assert_eq!(
            effective("triage").spec.risk,
            RiskTier::LowWrite,
            "the person's level wins"
        );
        let send = effective("send_message");
        assert!(send.spec.approval_required, "the mark can't be set off");
        assert_eq!(send.approval, ApprovalPolicy::AlwaysAsk);
        assert_eq!(send.approval_ignored, Some(ApprovalPolicy::Auto));
        assert!(effective("delete_all").disabled, "not listed: off");

        // A newer catalogue updates the rules; one that leaves the server out keeps them.
        let mut newer = mail_sample();
        newer["entries"][0]["tools"][0]["risk"] = "external_write".into();
        let newer = parse_json(&newer).unwrap();
        assert!(refresh_tool_rules(&newer, &mut settings));
        assert_eq!(
            settings.connect_tools["northwind"]
                .tool("search")
                .map(|t| t.risk),
            Some(RiskTier::ExternalWrite)
        );
        let mut gone = sample();
        gone["entries"][0]["server"]["url"] = "https://elsewhere.example/mcp".into();
        assert!(!refresh_tool_rules(
            &parse_json(&gone).unwrap(),
            &mut settings
        ));
        assert!(settings.connect_tools.contains_key("northwind"));

        // Removed: the rules go with it.
        settings.mcp_servers.clear();
        crate::tool_review::forget_removed(&mut settings);
        assert!(settings.connect_tools.is_empty());
    }

    /// Security review: Undo of a removal brings the entry's rules back with the server,
    /// and a server whose rules were lost gets them again from the catalogue.
    #[test]
    fn undo_and_refresh_keep_a_servers_tool_rules() {
        let cat = parse_json(&mail_sample()).unwrap();
        let st = app();
        st.connect_entry(&cat, "northwind").unwrap();
        st.remove_mcp_server_for_undo("northwind").unwrap();
        assert!(st.settings().unwrap().connect_tools.is_empty());
        st.restore_mcp_server_config("northwind").unwrap();
        assert_eq!(
            st.settings().unwrap().connect_tools.get("northwind"),
            Some(&cat.entries[0].tool_rules()),
            "Undo restores the rules"
        );

        // Lost some other way (or added by hand at the entry's address): the catalogue
        // puts them back.
        let mut settings = st.settings().unwrap();
        settings.connect_tools.clear();
        assert!(refresh_tool_rules(&cat, &mut settings));
        assert!(settings.connect_tools["northwind"].only_listed);
    }

    /// ADR-0022: Connect saves the entry's data rule with the server; a newer catalogue
    /// or a server typed at the entry's address gets it too, and a catalogue without it
    /// never drops a saved rule.
    #[test]
    fn connect_saves_the_entrys_data_rule_and_a_list_without_it_keeps_it() {
        let mut ruled = sample();
        ruled["entries"][0]["data_rules"] = "provider_mail".into();
        let cat = parse_json(&ruled).unwrap();
        let st = app();
        st.connect_entry(&cat, "northwind").unwrap();
        let mut settings = st.settings().unwrap();
        assert_eq!(
            settings.data_rules.get("mcp:northwind").map(String::as_str),
            Some("provider_mail")
        );
        assert!(
            !refresh_tool_rules(&cat, &mut settings),
            "already up to date"
        );
        assert!(!refresh_tool_rules(
            &parse_json(&sample()).unwrap(),
            &mut settings
        ));
        assert!(
            settings.data_rules.contains_key("mcp:northwind"),
            "never looser"
        );
        settings.data_rules.clear();
        assert!(
            refresh_tool_rules(&cat, &mut settings),
            "mended from the list"
        );
        assert!(settings.data_rules.contains_key("mcp:northwind"));
    }

    /// Review of #650: a server typed by hand at a Google entry's address gets its rules
    /// however the address is spelt.
    #[test]
    fn any_spelling_of_an_entrys_address_gets_its_rules() {
        let mut ruled = sample();
        ruled["entries"][0]["data_rules"] = "provider_mail".into();
        let cat = parse_json(&ruled).unwrap();
        for (i, url) in [
            "https://mcp.northwind.example/mcp/",
            "HTTPS://MCP.Northwind.Example/mcp",
            "https://mcp.northwind.example:443/mcp",
            "https://mcp.northwind.example./mcp//",
            " https://mcp.northwind.example/mcp#x",
        ]
        .into_iter()
        .enumerate()
        {
            let mut settings = crate::settings::Settings::default();
            settings
                .mcp_servers
                .push(dn_tools::McpServerConfig::http(format!("s{i}"), url));
            assert!(refresh_tool_rules(&cat, &mut settings), "{url}");
            assert_eq!(
                settings
                    .data_rules
                    .get(&format!("mcp:s{i}"))
                    .map(String::as_str),
                Some("provider_mail"),
                "{url}"
            );
        }
        for other in [
            "https://mcp.northwind.example/mcp/other",
            "https://mcp.northwind.example:8443/mcp",
            "http://mcp.northwind.example/mcp",
            "https://northwind.example/mcp",
        ] {
            assert_ne!(
                normalised(other),
                normalised("https://mcp.northwind.example/mcp"),
                "{other}"
            );
        }
    }

    /// Review of #650: a data rule goes by the entry's host, so another path, a query or
    /// an encoded path on that host still gets it; another host, port or scheme doesn't.
    #[test]
    fn a_data_rule_covers_every_path_on_the_entrys_host() {
        let mut ruled = sample();
        ruled["entries"][0]["data_rules"] = "provider_mail".into();
        let cat = parse_json(&ruled).unwrap();
        let rule_of = |url: &str| {
            let mut settings = crate::settings::Settings::default();
            settings
                .mcp_servers
                .push(dn_tools::McpServerConfig::http("x", url));
            refresh_tool_rules(&cat, &mut settings);
            settings.data_rules.get("mcp:x").cloned()
        };
        for url in [
            "https://mcp.northwind.example/mcp?x=1",
            "https://mcp.northwind.example/other",
            "https://mcp.northwind.example/%6Dcp",
            "https://MCP.northwind.example:443/",
        ] {
            assert_eq!(rule_of(url).as_deref(), Some("provider_mail"), "{url}");
        }
        for url in [
            "https://northwind.example/mcp",
            "https://mcp.northwind.example:8443/mcp",
            "http://mcp.northwind.example/mcp",
        ] {
            assert_eq!(rule_of(url), None, "{url}");
        }
    }

    #[test]
    fn connect_finds_a_server_added_by_hand_and_refuses_a_taken_id() {
        let cat = parse_json(&sample()).unwrap();
        let st = app();
        // The same address under another id: shown as added, not added twice.
        let mut by_hand = cat.entries[0].server_input(None).unwrap();
        by_hand.id = "my-tracker".into();
        st.save_mcp_server(&by_hand, None).unwrap();
        let v = view(&cat, &st.settings().unwrap().mcp_servers);
        assert_eq!(v.entries[0].server_id.as_deref(), Some("my-tracker"));
        assert!(st.connect_entry(&cat, "northwind").is_err());

        // The id taken by another server: refused, with a way out.
        let st = app();
        let mut other = cat.entries[0].server_input(None).unwrap();
        if let TransportInput::StreamableHttp { url, .. } = &mut other.transport {
            *url = "https://elsewhere.example/mcp".into();
        }
        st.save_mcp_server(&other, None).unwrap();
        let e = st.connect_entry(&cat, "northwind").unwrap_err();
        assert!(
            e.message.contains("add Northwind Issues by hand"),
            "{}",
            e.message
        );
        assert_eq!(st.settings().unwrap().mcp_servers.len(), 1);
    }

    #[test]
    fn an_entry_no_longer_reviewed_shows_only_when_added_and_cant_be_connected() {
        let mut v = sample();
        v["entries"][0]["review"]["status"] = "no_longer_reviewed".into();
        let cat = parse_json(&v).unwrap();
        assert!(view(&cat, &[]).entries.is_empty());
        let st = app();
        assert_eq!(
            st.connect_entry(&cat, "northwind").unwrap_err().code,
            "not_found"
        );
        st.save_mcp_server(&cat.entries[0].server_input(None).unwrap(), None)
            .unwrap();
        let shown = view(&cat, &st.settings().unwrap().mcp_servers);
        assert_eq!(shown.entries.len(), 1);
        assert!(!shown.entries[0].reviewed);
    }

    #[test]
    fn an_entry_no_longer_reviewed_is_not_offered() {
        let mut v = sample();
        v["entries"][0]["review"]["status"] = "no_longer_reviewed".into();
        assert!(!parse_json(&v).unwrap().entries[0].offered());
    }
}
