//! The Connect catalogue (ADR-0018): its signed JSON, the types it holds, and the checks on
//! an entry. The app and the Node both link this, so a Node can verify the catalogue an
//! entry comes from with the same code (ADR-0014 §6a and the design note on Connect on the
//! Node). Which key to trust, where the shipped bytes live and how an entry becomes a tool
//! server stay with the app.

use dn_core::capability::RiskTier;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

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
    pub fn check(&self) -> Result<(), CatalogueError> {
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
            let host = reqwest::Url::parse(&self.server.url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_default();
            if !host.ends_with(provider.server_domain()) {
                return bad("a server for a provider's own app must be on that provider's domain");
            }
        }
        Ok(())
    }

    pub fn reviewed(&self) -> bool {
        self.review.status == ReviewStatus::Reviewed
    }

    pub fn provider(&self) -> Option<OwnClientProvider> {
        match self.sign_in {
            SignIn::OwnClient { provider } => Some(provider),
            SignIn::Oauth => None,
        }
    }
}

/// The host of an https address, lowercase; none for anything else.
pub fn server_host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    (!authority.is_empty() && !authority.contains(['@', ':']))
        .then(|| authority.to_ascii_lowercase())
}

pub fn https(raw: &str) -> bool {
    reqwest::Url::parse(raw).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some_and(|h| !h.is_empty())
            && u.username().is_empty()
            && u.password().is_none()
    })
}

/// `{thread}` once, and nowhere a thread id could change the host: two ids give the same
/// https origin.
pub fn thread_template(t: &str) -> bool {
    let origin = |id: &str| {
        let raw = t.replace(THREAD, id);
        let u = reqwest::Url::parse(&raw).ok().filter(|_| https(&raw))?;
        Some((u.host_str()?.to_owned(), u.port_or_known_default()))
    };
    t.matches(THREAD).count() == 1
        && !t.replace(THREAD, "").contains(['{', '}'])
        && origin("a").is_some()
        && origin("a") == origin("b-_9")
}

pub const THREAD: &str = "{thread}";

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

impl Entry {
    /// What this entry says about its server's tools.
    pub fn tool_rules(&self) -> ToolRules {
        ToolRules {
            tools: self.tools.clone(),
            only_listed: self.only_listed_tools,
        }
    }
}
