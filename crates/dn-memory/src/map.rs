//! Entities and links (ADR-0020 §4.3): the people, organisations and projects memory is
//! about, their aliases, and typed links between them, beside the memory items.
//!
//! Rules enforced here, not left to callers:
//! - **Header facts** ([`observe`]) are active at once, but only what the mail vouches for:
//!   a name alias, a domain alias and a *works at* link come only from an authenticated
//!   sender. Everything else (an unauthenticated sender, any recipient, the recipients of
//!   the person's own sent mail too) gives at most an address alias, and each thing left
//!   out is reported in [`Observed::refused`].
//! - **Domains:** the caller passes the registrable domain it computed (by the Public Suffix
//!   List). It must contain the address's domain, and a shared mail provider's domain
//!   ([`SHARED_MAIL_DOMAINS`]) never becomes an organisation's alias.
//! - **No merge on a name.** Two people with the same name get a merge proposal, never a
//!   merge. Only the person merges ([`merge`]).
//! - **The person's own entity** ([`set_self`]) never gains anything from received data:
//!   their own addresses are skipped.
//! - **Model-proposed links** ([`propose_link`]) always wait as pending, whatever "Remember
//!   without asking" says. A link from someone else's content stays a claim about its source.
//! - **Ambiguity:** an alias that names two entities is returned as both ([`Lookup`]), and
//!   [`observe`] adds nothing to either.
//! - **Removal sticks:** what the person removes from what the mail made isn't made again;
//!   a link comes back only as a pending suggestion.
//! - **Deleting** an entity deletes its aliases and links, and keeps the memories about it,
//!   with the subject as plain text. Forgetting a source removes what came only from it.

use crate::store::{atomic, clean, conv, enabled, now_ms, writable};
use crate::{Forget, MemoryError, Result, Scope, Source, SourceKind, Status, Trust};
use dn_core::origin::{Origins, Removal};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

pub(crate) const MIGRATION: &str = r#"
CREATE TABLE memory_entities (
    id         TEXT PRIMARY KEY,
    scope      TEXT NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('person','organisation','project')),
    name       TEXT NOT NULL,
    is_self    INTEGER NOT NULL CHECK (is_self IN (0, 1)),
    created_by TEXT NOT NULL,
    origins    TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX memory_entities_scope ON memory_entities (scope, kind);
CREATE TABLE memory_aliases (
    id         TEXT PRIMARY KEY,
    entity_id  TEXT NOT NULL REFERENCES memory_entities(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL CHECK (kind IN ('email','name','domain')),
    value      TEXT NOT NULL,
    created_by TEXT NOT NULL,
    origins    TEXT,
    created_at INTEGER NOT NULL,
    UNIQUE (entity_id, kind, value)
);
CREATE INDEX memory_aliases_value ON memory_aliases (kind, value);
CREATE TABLE memory_links (
    id          TEXT PRIMARY KEY,
    scope       TEXT NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('works_at','member_of','about','owes','owed')),
    entity_id   TEXT NOT NULL REFERENCES memory_entities(id) ON DELETE CASCADE,
    other_id    TEXT REFERENCES memory_entities(id) ON DELETE CASCADE,
    target      TEXT,
    item_id     TEXT,
    due_at      INTEGER,
    status      TEXT NOT NULL CHECK (status IN ('pending','active','superseded','retracted')),
    trust       INTEGER NOT NULL CHECK (trust BETWEEN 0 AND 3),
    third_party INTEGER NOT NULL CHECK (third_party IN (0, 1)),
    created_by  TEXT NOT NULL,
    valid_from  INTEGER NOT NULL,
    valid_to    INTEGER,
    origins     TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);
CREATE INDEX memory_links_entity ON memory_links (entity_id, status);
CREATE INDEX memory_links_other ON memory_links (other_id, status);
-- Where an alias or a link came from (row_id is the alias's or the link's id).
CREATE TABLE memory_map_sources (
    row_id          TEXT NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('message','file','item','addon','settings')),
    ref_id          TEXT NOT NULL,
    conversation_id TEXT,
    title           TEXT NOT NULL,
    at              INTEGER NOT NULL,
    PRIMARY KEY (row_id, kind, ref_id)
);
CREATE INDEX memory_map_sources_ref ON memory_map_sources (kind, ref_id);
CREATE INDEX memory_map_sources_conversation ON memory_map_sources (conversation_id);
CREATE TABLE memory_merges (
    id         TEXT PRIMARY KEY,
    a          TEXT NOT NULL REFERENCES memory_entities(id) ON DELETE CASCADE,
    b          TEXT NOT NULL REFERENCES memory_entities(id) ON DELETE CASCADE,
    reason     TEXT NOT NULL CHECK (reason IN ('same_name')),
    status     TEXT NOT NULL CHECK (status IN ('pending','separate','dismissed')),
    created_at INTEGER NOT NULL,
    UNIQUE (a, b)
);
-- What the person removed from what the mail made, so it isn't made again.
CREATE TABLE memory_map_removed (
    what    TEXT PRIMARY KEY,
    origins TEXT
);
ALTER TABLE memory_items ADD COLUMN subject_entity TEXT;
"#;

str_enum!(EntityKind {
    Person = "person",
    Organisation = "organisation",
    Project = "project",
});

str_enum!(AliasKind {
    Email = "email",
    Name = "name",
    Domain = "domain",
});

// How one entity relates to another, to a thread, or to the person. The commitment links are
// read from the entity's side: `OwesUser` ("Dana owes you the form"), `OwedByUser` ("you owe
// Dana the draft"). The stored values stay `owes` and `owed`.
str_enum!(LinkKind {
    WorksAt = "works_at",
    MemberOf = "member_of",
    About = "about",
    OwesUser = "owes",
    OwedByUser = "owed",
});

/// Who made a row from mail headers (as `created_by`).
pub const HEADERS: &str = "headers";
const USER: &str = "user";

/// Mail providers whose domain many unrelated people share. Never an organisation's alias.
pub const SHARED_MAIL_DOMAINS: &[&str] = &[
    "126.com",
    "139.com",
    "163.com",
    "alice.it",
    "aliyun.com",
    "aol.com",
    "arcor.de",
    "att.net",
    "bell.net",
    "bigpond.com",
    "bk.ru",
    "bluewin.ch",
    "bol.com.br",
    "btinternet.com",
    "comcast.net",
    "cox.net",
    "daum.net",
    "disroot.org",
    "duck.com",
    "email.com",
    "fastmail.com",
    "fastmail.fm",
    "foxmail.com",
    "free.fr",
    "freenet.de",
    "gmail.com",
    "gmx.at",
    "gmx.ch",
    "gmx.com",
    "gmx.de",
    "gmx.net",
    "googlemail.com",
    "hanmail.net",
    "hey.com",
    "hispeed.ch",
    "home.nl",
    "hotmail.com",
    "hushmail.com",
    "icloud.com",
    "inbox.com",
    "inbox.ru",
    "interia.pl",
    "kpnmail.nl",
    "laposte.net",
    "libero.it",
    "list.ru",
    "live.com",
    "lycos.com",
    "mac.com",
    "mail.com",
    "mail.de",
    "mail.ru",
    "mailbox.org",
    "mailfence.com",
    "me.com",
    "msn.com",
    "naver.com",
    "nifty.com",
    "ntlworld.com",
    "o2.pl",
    "ocn.ne.jp",
    "onet.pl",
    "optusnet.com.au",
    "orange.fr",
    "outlook.com",
    "pm.me",
    "posteo.de",
    "posteo.net",
    "proton.me",
    "protonmail.ch",
    "protonmail.com",
    "qq.com",
    "rambler.ru",
    "rediffmail.com",
    "riseup.net",
    "rocketmail.com",
    "rogers.com",
    "runbox.com",
    "sbcglobal.net",
    "seznam.cz",
    "sfr.fr",
    "shaw.ca",
    "sina.com",
    "sky.com",
    "skynet.be",
    "sohu.com",
    "startmail.com",
    "t-online.de",
    "talktalk.net",
    "telenet.be",
    "terra.com.br",
    "tiscali.it",
    "tuta.com",
    "tuta.io",
    "tutanota.com",
    "tutanota.de",
    "ukr.net",
    "uol.com.br",
    "usa.com",
    "verizon.net",
    "virgilio.it",
    "virginmedia.com",
    "wanadoo.fr",
    "web.de",
    "wp.pl",
    "xtra.co.nz",
    "yahoo.com",
    "yandex.com",
    "yandex.ru",
    "yeah.net",
    "ymail.com",
    "ziggo.nl",
    "zoho.com",
];

/// Providers whose every country domain is shared too (`yahoo.co.uk`, `outlook.de`): matched
/// on the registrable domain's first label.
pub const SHARED_MAIL_PROVIDERS: &[&str] = &[
    "aol",
    "gmail",
    "gmx",
    "googlemail",
    "hotmail",
    "icloud",
    "live",
    "mail",
    "naver",
    "msn",
    "outlook",
    "proton",
    "protonmail",
    "rambler",
    "rediffmail",
    "seznam",
    "tuta",
    "tutanota",
    "yahoo",
    "yandex",
    "ymail",
    "zoho",
];

/// Domains under which anyone can get their own tenant or relay address
/// (`evil.onmicrosoft.com`, a forwarding alias): never an organisation's alias, whatever
/// the label before them. The Public Suffix List's private section splits some of these
/// into separate registrable domains, which is why they are matched as suffixes here.
pub const MULTI_TENANT_SUFFIXES: &[&str] = &[
    "addy.io",
    "anonaddy.com",
    "anonaddy.me",
    "duck.com",
    "gappssmtp.com",
    "googlegroups.com",
    "mozmail.com",
    "onmicrosoft.com",
    "privaterelay.appleid.com",
    "simplelogin.co",
    "simplelogin.com",
    "slmail.me",
];

pub fn is_shared_mail_domain(domain: &str) -> bool {
    SHARED_MAIL_DOMAINS.contains(&domain)
        || domain
            .split('.')
            .next()
            .is_some_and(|label| SHARED_MAIL_PROVIDERS.contains(&label))
        || MULTI_TENANT_SUFFIXES
            .iter()
            .any(|t| domain == *t || domain.ends_with(&format!(".{t}")))
}

/// A person, organisation or project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entity {
    pub id: String,
    pub scope: Scope,
    pub kind: EntityKind,
    pub name: String,
    /// The person themselves.
    pub is_self: bool,
    /// `user`, `headers`, or the model that proposed it.
    pub created_by: String,
    #[serde(default)]
    pub origins: Origins,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Another way an entity is written: an address, a name spelling or a domain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alias {
    pub id: String,
    pub entity_id: String,
    pub kind: AliasKind,
    pub value: String,
    pub created_by: String,
    #[serde(default)]
    pub origins: Origins,
    pub created_at: i64,
    pub sources: Vec<Source>,
}

/// A typed link, with the fields of a memory item (§4.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    pub scope: Scope,
    pub kind: LinkKind,
    /// The person (works at, member of, a commitment), organisation (member of, a commitment)
    /// or project (about). For a commitment, the side that owes or is owed: [`LinkKind::OwesUser`]
    /// means this entity owes the person, [`LinkKind::OwedByUser`] that the person owes it.
    pub entity_id: String,
    /// The organisation (works at) or project (member of).
    pub other_id: Option<String>,
    /// What a project is about: a thread, chat or file, as the caller names it.
    pub target: Option<String>,
    /// The commitment's memory item (`OwesUser`, `OwedByUser`).
    pub item_id: Option<String>,
    pub due_at: Option<i64>,
    pub status: Status,
    pub trust: Trust,
    /// A claim about its source, from someone else's content.
    pub third_party: bool,
    pub created_by: String,
    pub valid_from: i64,
    pub valid_to: Option<i64>,
    #[serde(default)]
    pub origins: Origins,
    pub created_at: i64,
    pub updated_at: i64,
    pub sources: Vec<Source>,
}

/// An entity with its aliases and links (active and pending, either end).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityDetail {
    pub entity: Entity,
    pub aliases: Vec<Alias>,
    pub links: Vec<Link>,
}

/// What an alias names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    None,
    One(Entity),
    /// Two or more: the surface asks, nothing picks one.
    Ambiguous(Vec<Entity>),
}

/// "These might be one": shown in Waiting for you, merged only by the person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeProposal {
    pub id: String,
    pub a: String,
    pub b: String,
    /// Why: `same_name`.
    pub reason: String,
    pub created_at: i64,
}

/// One address in a mail's headers.
#[derive(Clone, Debug, Default)]
pub struct Party {
    pub address: String,
    pub display_name: Option<String>,
    /// The address's registrable domain, computed by the caller with the Public Suffix
    /// List *including its private section* (so `tenant.example-host.com` is its own
    /// domain, not `example-host.com`), as an ASCII A-label. A domain not yet in the map
    /// always makes a new organisation; it never joins an existing one, whatever its name.
    pub registrable_domain: Option<String>,
}

/// One mail's headers, as the mail source checked them.
#[derive(Clone, Debug)]
pub struct Observation {
    pub scope: Scope,
    /// The message.
    pub source: Source,
    /// The sender is authenticated (the source's DMARC/DKIM/SPF result).
    pub authenticated: bool,
    /// The person sent it: the sender is them, and the recipients' addresses are theirs to
    /// vouch for. Only the addresses: a reply copies the recipients' display names from the
    /// mail it answers, so a name comes from the person's contacts or their own words.
    pub sent_by_user: bool,
    pub from: Party,
    /// To and Cc.
    pub to: Vec<Party>,
    /// The mail's origin (ADR-0022), so removing that service's data removes what it made.
    pub origins: Origins,
}

/// What [`observe`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Observed {
    /// The entities the mail's people now resolve to.
    pub entities: Vec<String>,
    /// Addresses or domains that name two or more entities: nothing was added to them.
    pub ambiguous: Vec<(String, Vec<String>)>,
    pub refused: Vec<Refused>,
}

/// Something the headers would have made, and why it wasn't.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub address: String,
    pub what: Refusable,
    pub why: RefusedWhy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusable {
    Person,
    NameAlias,
    DomainAlias,
    WorksAt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusedWhy {
    /// The sender isn't authenticated, or the party is a recipient of received mail.
    NotVouched,
    SharedMailDomain,
    /// The registrable domain doesn't contain the address's domain.
    DomainMismatch,
    BadAddress,
    BadDomain,
    /// Too long, or with hidden direction or zero-width characters.
    BadName,
    /// Past the first [`MAX_RECIPIENTS`] recipients of one mail.
    TooManyRecipients,
    /// The person removed it before.
    RemovedByYou,
}

/// The longest name or name alias, in characters.
pub const MAX_NAME_CHARS: usize = 200;
/// The longest address (RFC 5321's limit).
pub const MAX_ADDRESS_CHARS: usize = 320;
/// The recipients of one mail that [`observe`] looks at.
pub const MAX_RECIPIENTS: usize = 100;

/// Characters that hide, join or reorder text (controls, format characters and other
/// default-ignorable code points): never in a name or an address.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
            | '\u{0600}'..='\u{0605}' | '\u{06DD}' | '\u{070F}' | '\u{08E2}'
            | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}'
            | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}' | '\u{110BD}' | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}')
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Latin,
    Greek,
    Cyrillic,
}

fn script(c: char) -> Option<Script> {
    match c {
        'a'..='z' | 'A'..='Z' | '\u{00C0}'..='\u{024F}' | '\u{1E00}'..='\u{1EFF}' => {
            Some(Script::Latin)
        }
        '\u{0370}'..='\u{03FF}' | '\u{1F00}'..='\u{1FFF}' => Some(Script::Greek),
        '\u{0400}'..='\u{052F}' => Some(Script::Cyrillic),
        _ => None,
    }
}

/// Letters from more than one of Latin, Greek and Cyrillic in one word: a lookalike
/// ("Jаne" with a Cyrillic а), never a real name.
fn mixed_script(n: &str) -> bool {
    n.split_whitespace().any(|w| {
        let mut seen = None;
        w.chars()
            .filter_map(script)
            .any(|s| *seen.get_or_insert(s) != s)
    })
}

/// A name folded for comparing: lower case, single spaces, and the Greek and Cyrillic
/// letters that look like Latin ones read as those.
fn skeleton(n: &str) -> String {
    n.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'а' | 'α' => 'a',
            'в' | 'β' => 'b',
            'с' | 'ς' => 'c',
            'ԁ' => 'd',
            'е' | 'ε' => 'e',
            'һ' | 'η' => 'h',
            'і' | 'ι' | 'ı' => 'i',
            'ј' => 'j',
            'к' | 'κ' => 'k',
            'м' | 'μ' => 'm',
            'п' | 'ν' => 'n',
            'о' | 'ο' => 'o',
            'р' | 'ρ' => 'p',
            'ѕ' => 's',
            'т' | 'τ' => 't',
            'у' | 'υ' => 'y',
            'х' | 'χ' => 'x',
            'ᴢ' | 'ζ' => 'z',
            other => other,
        })
        .collect()
}

/// A name the person or the mail gives, checked.
fn name_value(v: &str) -> Result<String> {
    let n = clean("name", v)?;
    if n.chars().count() > MAX_NAME_CHARS || n.chars().any(hidden) || mixed_script(&n) {
        return Err(MemoryError::Invalid(format!(
            "a name is at most {MAX_NAME_CHARS} characters, with no hidden characters and \
             no lookalike letters mixed in"
        )));
    }
    Ok(n)
}

/// A link the person makes (filing a thread under a project, "Add …", confirming in chat).
#[derive(Clone, Debug)]
pub struct NewLink {
    pub kind: LinkKind,
    pub entity_id: String,
    pub other_id: Option<String>,
    pub target: Option<String>,
    pub item_id: Option<String>,
    pub due_at: Option<i64>,
    pub source: Option<Source>,
}

/// A link the model read in text, from the extraction pass.
#[derive(Clone, Debug)]
pub struct LinkSuggestion {
    pub link: NewLink,
    pub third_party: bool,
    /// `model:<model id>@<prompt version>`.
    pub created_by: String,
    pub sources: Vec<Source>,
    pub origins: Origins,
}

/// What the list of one kind shows.
#[derive(Clone, Debug, Default)]
pub struct EntityFilter {
    pub kind: Option<EntityKind>,
    pub scope: Option<Scope>,
    /// Words in the name or an alias.
    pub query: Option<String>,
}

/// A deleted entity, held by the app for Undo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedEntity {
    pub detail: EntityDetail,
    pub merges: Vec<MergeProposal>,
    /// Memory items that named it as their subject.
    pub items: Vec<String>,
}

/// What an Undo couldn't bring back: aliases and links whose sources were forgotten or
/// whose origin was removed since, or (links) whose other end is gone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// Removal records not put back, because their origin was removed since.
    pub left_out_removals: usize,
    /// Entities whose own origin was removed, or that the mail made and nothing of is left.
    pub left_out_entities: Vec<String>,
    pub left_out_aliases: Vec<String>,
    pub left_out_links: Vec<String>,
}

/// A merge, held by the app for Undo ([`unmerge`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Merged {
    pub into: String,
    pub from: DeletedEntity,
    /// The copies the merge made on `into`, which an Undo takes back.
    pub moved_aliases: Vec<String>,
    pub moved_links: Vec<String>,
}

// ---- rows

const ENTITY_COLS: &str =
    "id, scope, kind, name, is_self, created_by, origins, created_at, updated_at";
const ALIAS_COLS: &str = "id, entity_id, kind, value, created_by, origins, created_at";
const LINK_COLS: &str = "id, scope, kind, entity_id, other_id, target, item_id, due_at, status, \
                         trust, third_party, created_by, valid_from, valid_to, origins, created_at, \
                         updated_at";

fn origins_from(v: Option<String>) -> rusqlite::Result<Origins> {
    conv(Origins::from_json(v.as_deref()).map_err(|e| MemoryError::Invalid(e.to_string())))
}

fn entity_from(r: &Row<'_>) -> rusqlite::Result<Entity> {
    Ok(Entity {
        id: r.get(0)?,
        scope: conv(Scope::parse(&r.get::<_, String>(1)?))?,
        kind: conv(EntityKind::parse(&r.get::<_, String>(2)?))?,
        name: r.get(3)?,
        is_self: r.get::<_, i64>(4)? == 1,
        created_by: r.get(5)?,
        origins: origins_from(r.get(6)?)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

fn alias_from(r: &Row<'_>) -> rusqlite::Result<Alias> {
    Ok(Alias {
        id: r.get(0)?,
        entity_id: r.get(1)?,
        kind: conv(AliasKind::parse(&r.get::<_, String>(2)?))?,
        value: r.get(3)?,
        created_by: r.get(4)?,
        origins: origins_from(r.get(5)?)?,
        created_at: r.get(6)?,
        sources: Vec::new(),
    })
}

fn link_from(r: &Row<'_>) -> rusqlite::Result<Link> {
    Ok(Link {
        id: r.get(0)?,
        scope: conv(Scope::parse(&r.get::<_, String>(1)?))?,
        kind: conv(LinkKind::parse(&r.get::<_, String>(2)?))?,
        entity_id: r.get(3)?,
        other_id: r.get(4)?,
        target: r.get(5)?,
        item_id: r.get(6)?,
        due_at: r.get(7)?,
        status: conv(Status::parse(&r.get::<_, String>(8)?))?,
        trust: conv(Trust::from_i64(r.get(9)?))?,
        third_party: r.get::<_, i64>(10)? == 1,
        created_by: r.get(11)?,
        valid_from: r.get(12)?,
        valid_to: r.get(13)?,
        origins: origins_from(r.get(14)?)?,
        created_at: r.get(15)?,
        updated_at: r.get(16)?,
        sources: Vec::new(),
    })
}

fn sources_of(conn: &Connection, row_id: &str) -> Result<Vec<Source>> {
    let mut st = conn.prepare(
        "SELECT kind, ref_id, conversation_id, title, at FROM memory_map_sources \
         WHERE row_id = ?1 ORDER BY at, ref_id",
    )?;
    let v = st
        .query_map([row_id], |r| {
            Ok(Source {
                kind: conv(SourceKind::parse(&r.get::<_, String>(0)?))?,
                ref_id: r.get(1)?,
                conversation_id: r.get(2)?,
                title: r.get(3)?,
                at: r.get(4)?,
                quote: None,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(v)
}

fn add_source(conn: &Connection, row_id: &str, s: &Source) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO memory_map_sources (row_id, kind, ref_id, conversation_id, title, at) \
         VALUES (?1,?2,?3,?4,?5,?6)",
        params![row_id, s.kind.as_str(), s.ref_id, s.conversation_id, s.title, s.at],
    )?;
    Ok(())
}

fn tombstone(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO memory_tombstones (id, deleted_at) VALUES (?1, ?2)",
        params![id, now_ms()],
    )?;
    Ok(())
}

fn insert_entity(conn: &Connection, e: &Entity) -> Result<()> {
    conn.execute(
        &format!("INSERT INTO memory_entities ({ENTITY_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)"),
        params![
            e.id,
            e.scope.to_string(),
            e.kind.as_str(),
            e.name,
            e.is_self as i64,
            e.created_by,
            e.origins.to_json(),
            e.created_at,
            e.updated_at
        ],
    )?;
    conn.execute("DELETE FROM memory_tombstones WHERE id = ?1", [&e.id])?;
    Ok(())
}

fn insert_alias(conn: &Connection, a: &Alias) -> Result<()> {
    conn.execute(
        &format!("INSERT INTO memory_aliases ({ALIAS_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7)"),
        params![
            a.id,
            a.entity_id,
            a.kind.as_str(),
            a.value,
            a.created_by,
            a.origins.to_json(),
            a.created_at
        ],
    )?;
    for s in &a.sources {
        add_source(conn, &a.id, s)?;
    }
    conn.execute("DELETE FROM memory_tombstones WHERE id = ?1", [&a.id])?;
    Ok(())
}

fn insert_link(conn: &Connection, l: &Link) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO memory_links ({LINK_COLS}) VALUES \
             (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)"
        ),
        params![
            l.id,
            l.scope.to_string(),
            l.kind.as_str(),
            l.entity_id,
            l.other_id,
            l.target,
            l.item_id,
            l.due_at,
            l.status.as_str(),
            l.trust as i64,
            l.third_party as i64,
            l.created_by,
            l.valid_from,
            l.valid_to,
            l.origins.to_json(),
            l.created_at,
            l.updated_at
        ],
    )?;
    for s in &l.sources {
        add_source(conn, &l.id, s)?;
    }
    conn.execute("DELETE FROM memory_tombstones WHERE id = ?1", [&l.id])?;
    Ok(())
}

fn new_entity(scope: Scope, kind: EntityKind, name: String, created_by: &str) -> Entity {
    let now = now_ms();
    Entity {
        id: dn_core::Id::new().to_string(),
        scope,
        kind,
        name,
        is_self: false,
        created_by: created_by.into(),
        origins: Origins::new(),
        created_at: now,
        updated_at: now,
    }
}

fn new_alias(entity_id: &str, kind: AliasKind, value: String, created_by: &str) -> Alias {
    Alias {
        id: dn_core::Id::new().to_string(),
        entity_id: entity_id.into(),
        kind,
        value,
        created_by: created_by.into(),
        origins: Origins::new(),
        created_at: now_ms(),
        sources: Vec::new(),
    }
}

fn settings_source(entity_id: &str) -> Source {
    Source {
        kind: SourceKind::Settings,
        ref_id: entity_id.into(),
        conversation_id: None,
        title: "Settings".into(),
        at: now_ms(),
        quote: None,
    }
}

// ---- normalising

/// A mail address, lower-cased, or `None` when it isn't one.
pub fn normalize_address(a: &str) -> Option<String> {
    let a = a
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim();
    let a = a.to_lowercase();
    let (local, domain) = a.split_once('@')?;
    let ok = !local.is_empty()
        && !domain.contains('@')
        && normalize_domain(domain).as_deref() == Some(domain)
        && a.chars().count() <= MAX_ADDRESS_CHARS
        && !a.chars().any(|c| c.is_whitespace() || hidden(c));
    ok.then_some(a)
}

/// A domain, lower-cased without a trailing dot, or `None` when it isn't one. Only ASCII:
/// callers pass internationalised domains as A-labels (`xn--…`), so one domain can't be
/// written two ways, and a lookalike shows as its `xn--` form.
pub fn normalize_domain(d: &str) -> Option<String> {
    let d = d.trim().trim_end_matches('.').to_ascii_lowercase();
    let ok = d.contains('.')
        && !d.starts_with('.')
        && !d.contains("..")
        && d.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    ok.then_some(d)
}

fn alias_value(kind: AliasKind, v: &str) -> Result<String> {
    let bad = || MemoryError::Invalid(format!("not a valid {}: {v:?}", kind.as_str()));
    match kind {
        AliasKind::Email => normalize_address(v).ok_or_else(bad),
        AliasKind::Domain => normalize_domain(v).ok_or_else(bad),
        AliasKind::Name => name_value(v),
    }
}

/// The mail's display name: `Ok(None)` when there's none worth keeping, `Err` when it's
/// refused (too long, hidden characters).
fn display_name(p: &Party, address: &str) -> std::result::Result<Option<String>, ()> {
    let Some(n) = p.display_name.as_deref() else {
        return Ok(None);
    };
    let n = n.trim().trim_matches('"').trim();
    if n.is_empty() || n.eq_ignore_ascii_case(address) {
        return Ok(None);
    }
    // A display name that is another address ("ceo@example.com" <x@evil.test>) is a
    // disguise, not a name.
    if n.contains('@') {
        return Err(());
    }
    name_value(n).map(Some).map_err(|_| ())
}

fn removed_key_alias(scope: &Scope, kind: AliasKind, value: &str) -> String {
    format!("alias|{scope}|{}|{value}", kind.as_str())
}

fn removed_key_link(kind: LinkKind, entity: &str, other: Option<&str>) -> String {
    format!("link|{}|{entity}|{}", kind.as_str(), other.unwrap_or(""))
}

fn is_removed(conn: &Connection, key: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM memory_map_removed WHERE what = ?1",
            [key],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn mark_removed(conn: &Connection, key: &str, origins: &Origins) -> Result<()> {
    let before: Option<Option<String>> = conn
        .query_row(
            "SELECT origins FROM memory_map_removed WHERE what = ?1",
            [key],
            |r| r.get(0),
        )
        .optional()?;
    let all = match before {
        Some(o) => origins_from(o)?.union(origins),
        None => origins.clone(),
    };
    conn.execute(
        "INSERT OR REPLACE INTO memory_map_removed (what, origins) VALUES (?1, ?2)",
        params![key, all.to_json()],
    )?;
    Ok(())
}

/// Adds `origins` to a row the mail touched again, so removing that origin finds it.
fn add_origins(conn: &Connection, table: &str, id: &str, origins: &Origins) -> Result<()> {
    if origins.is_empty() {
        return Ok(());
    }
    let before: Option<String> = conn.query_row(
        &format!("SELECT origins FROM {table} WHERE id = ?1"),
        [id],
        |r| r.get(0),
    )?;
    let all = origins_from(before)?.union(origins);
    conn.execute(
        &format!("UPDATE {table} SET origins = ?2 WHERE id = ?1"),
        params![id, all.to_json()],
    )?;
    Ok(())
}

// ---- reading

pub fn get_entity(conn: &Connection, id: &str) -> Result<Option<Entity>> {
    Ok(conn
        .query_row(
            &format!("SELECT {ENTITY_COLS} FROM memory_entities WHERE id = ?1"),
            [id],
            entity_from,
        )
        .optional()?)
}

fn must_entity(conn: &Connection, id: &str) -> Result<Entity> {
    get_entity(conn, id)?.ok_or_else(|| MemoryError::NotFound(id.into()))
}

fn aliases_of(conn: &Connection, entity_id: &str) -> Result<Vec<Alias>> {
    let mut st = conn.prepare(&format!(
        "SELECT {ALIAS_COLS} FROM memory_aliases WHERE entity_id = ?1 ORDER BY kind, value"
    ))?;
    let mut v: Vec<Alias> = st
        .query_map([entity_id], alias_from)?
        .collect::<rusqlite::Result<_>>()?;
    for a in &mut v {
        a.sources = sources_of(conn, &a.id)?;
    }
    Ok(v)
}

fn links_where(conn: &Connection, cond: &str, arg: &str) -> Result<Vec<Link>> {
    let mut st = conn.prepare(&format!(
        "SELECT {LINK_COLS} FROM memory_links WHERE {cond} ORDER BY created_at, id"
    ))?;
    let mut v: Vec<Link> = st
        .query_map([arg], link_from)?
        .collect::<rusqlite::Result<_>>()?;
    for l in &mut v {
        l.sources = sources_of(conn, &l.id)?;
    }
    Ok(v)
}

pub fn get_link(conn: &Connection, id: &str) -> Result<Option<Link>> {
    Ok(links_where(conn, "id = ?1", id)?.pop())
}

fn must_link(conn: &Connection, id: &str) -> Result<Link> {
    get_link(conn, id)?.ok_or_else(|| MemoryError::NotFound(id.into()))
}

/// An entity with its aliases and its active and pending links, at either end.
pub fn entity(conn: &Connection, id: &str) -> Result<Option<EntityDetail>> {
    let Some(entity) = get_entity(conn, id)? else {
        return Ok(None);
    };
    Ok(Some(EntityDetail {
        aliases: aliases_of(conn, id)?,
        links: links_where(
            conn,
            "(entity_id = ?1 OR other_id = ?1) AND status IN ('active','pending')",
            id,
        )?,
        entity,
    }))
}

/// The active links of an entity, at either end: what reads may use. Pending links are
/// never returned here.
pub fn active_links(conn: &Connection, id: &str) -> Result<Vec<Link>> {
    links_where(
        conn,
        "(entity_id = ?1 OR other_id = ?1) AND status = 'active'",
        id,
    )
}

/// The People, Organisations or Projects list, by name.
pub fn list_entities(conn: &Connection, f: &EntityFilter) -> Result<Vec<Entity>> {
    let mut st = conn.prepare(&format!(
        "SELECT {ENTITY_COLS} FROM memory_entities e \
         WHERE (?1 IS NULL OR kind = ?1) AND (?2 IS NULL OR scope = ?2) \
         AND (?3 IS NULL OR instr(lower(name), lower(?3)) > 0 OR EXISTS \
              (SELECT 1 FROM memory_aliases a WHERE a.entity_id = e.id \
               AND instr(lower(a.value), lower(?3)) > 0)) \
         ORDER BY name COLLATE NOCASE, id"
    ))?;
    let v = st
        .query_map(
            params![
                f.kind.map(EntityKind::as_str),
                f.scope.as_ref().map(Scope::to_string),
                f.query.as_deref().map(str::trim).filter(|q| !q.is_empty())
            ],
            entity_from,
        )?
        .collect::<rusqlite::Result<_>>()?;
    Ok(v)
}

/// The entities an alias names in `scopes`.
pub fn lookup(conn: &Connection, scopes: &[Scope], kind: AliasKind, value: &str) -> Result<Lookup> {
    let value = alias_value(kind, value)?;
    let mut found = Vec::new();
    for s in scopes {
        found.extend(matching_alias(conn, s, kind, &value)?);
    }
    Ok(match found.len() {
        0 => Lookup::None,
        1 => Lookup::One(found.remove(0)),
        _ => Lookup::Ambiguous(found),
    })
}

fn matching_alias(
    conn: &Connection,
    scope: &Scope,
    kind: AliasKind,
    value: &str,
) -> Result<Vec<Entity>> {
    // A name matches an entity's own name too.
    let cmp = if kind == AliasKind::Name {
        "((a.kind = ?2 AND a.value = ?3 COLLATE NOCASE) OR e.name = ?3 COLLATE NOCASE)"
    } else {
        "a.kind = ?2 AND a.value = ?3"
    };
    let cols = ENTITY_COLS
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut st = conn.prepare(&format!(
        "SELECT DISTINCT {cols} FROM memory_entities e LEFT JOIN memory_aliases a ON e.id = a.entity_id \
         WHERE e.scope = ?1 AND {cmp} ORDER BY e.created_at, e.id"
    ))?;
    let v = st
        .query_map(
            params![scope.to_string(), kind.as_str(), value],
            entity_from,
        )?
        .collect::<rusqlite::Result<_>>()?;
    Ok(v)
}

/// Links waiting for the person (model-proposed, or made again after a removal).
pub fn pending_links(conn: &Connection) -> Result<Vec<Link>> {
    links_where(conn, "status = ?1", Status::Pending.as_str())
}

/// Merge proposals waiting for the person.
pub fn merge_proposals(conn: &Connection) -> Result<Vec<MergeProposal>> {
    merges_where(conn, "status = 'pending'", None)
}

fn merges_where(conn: &Connection, cond: &str, entity: Option<&str>) -> Result<Vec<MergeProposal>> {
    let mut st = conn.prepare(&format!(
        "SELECT id, a, b, reason, created_at FROM memory_merges WHERE {cond} ORDER BY created_at, id"
    ))?;
    let map = |r: &Row<'_>| {
        Ok(MergeProposal {
            id: r.get(0)?,
            a: r.get(1)?,
            b: r.get(2)?,
            reason: r.get(3)?,
            created_at: r.get(4)?,
        })
    };
    let v = match entity {
        Some(e) => st.query_map([e], map)?.collect::<rusqlite::Result<_>>()?,
        None => st.query_map([], map)?.collect::<rusqlite::Result<_>>()?,
    };
    Ok(v)
}

// ---- header facts

/// Records one mail's headers: its people by address, and what the mail vouches for.
pub fn observe(conn: &Connection, o: &Observation) -> Result<Observed> {
    atomic(conn, || {
        if !enabled(conn)? {
            return Err(MemoryError::Off);
        }
        writable(conn, &o.origins)?;
        if forgotten(conn, &o.source)? {
            // The person forgot this mail: seeing it again doesn't bring it back.
            return Err(MemoryError::SourcesGone);
        }
        let mut out = Observed::default();
        for p in o.to.iter().skip(MAX_RECIPIENTS) {
            refuse(
                &mut out,
                p.address.trim(),
                Refusable::Person,
                RefusedWhy::TooManyRecipients,
            );
        }
        let to = o.to.iter().take(MAX_RECIPIENTS);
        let parties: Vec<(&Party, bool)> = if o.sent_by_user {
            to.map(|p| (p, false)).collect()
        } else if o.authenticated {
            std::iter::once((&o.from, true))
                .chain(to.map(|p| (p, false)))
                .collect()
        } else {
            vec![(&o.from, false)]
        };
        for (p, vouched) in parties {
            observe_party(conn, o, p, vouched, &mut out)?;
        }
        Ok(out)
    })
}

fn refuse(out: &mut Observed, address: &str, what: Refusable, why: RefusedWhy) {
    out.refused.push(Refused {
        address: address.into(),
        what,
        why,
    });
}

fn self_has(conn: &Connection, scope: &Scope, address: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM memory_aliases a JOIN memory_entities e ON e.id = a.entity_id \
             WHERE e.is_self = 1 AND e.scope = ?1 AND a.kind = 'email' AND a.value = ?2",
            params![scope.to_string(), address],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Adds `value` as an alias of `entity` from the mail, or just its source when it's there.
fn header_alias(
    conn: &Connection,
    o: &Observation,
    entity_id: &str,
    kind: AliasKind,
    value: &str,
) -> Result<()> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM memory_aliases WHERE entity_id = ?1 AND kind = ?2 AND value = ?3",
            params![entity_id, kind.as_str(), value],
            |r| r.get(0),
        )
        .optional()?;
    match existing {
        Some(id) => {
            add_origins(conn, "memory_aliases", &id, &o.origins)?;
            add_source(conn, &id, &o.source)
        }
        None => {
            let mut a = new_alias(entity_id, kind, value.into(), HEADERS);
            a.origins = o.origins.clone();
            a.sources = vec![o.source.clone()];
            insert_alias(conn, &a)
        }
    }
}

fn observe_party(
    conn: &Connection,
    o: &Observation,
    p: &Party,
    vouched: bool,
    out: &mut Observed,
) -> Result<()> {
    let Some(addr) = normalize_address(&p.address) else {
        refuse(
            out,
            p.address.trim(),
            Refusable::Person,
            RefusedWhy::BadAddress,
        );
        return Ok(());
    };
    if self_has(conn, &o.scope, &addr)? {
        return Ok(());
    }
    if is_removed(conn, &removed_key_alias(&o.scope, AliasKind::Email, &addr))? {
        refuse(out, &addr, Refusable::Person, RefusedWhy::RemovedByYou);
        return Ok(());
    }
    let name = match display_name(p, &addr) {
        Ok(n) => n,
        Err(()) => {
            refuse(out, &addr, Refusable::NameAlias, RefusedWhy::BadName);
            None
        }
    };
    let mut people = matching_alias(conn, &o.scope, AliasKind::Email, &addr)?;
    let person = match people.len() {
        0 => {
            // A name someone else already has stays an alias: the new person is listed by
            // their address, so a stranger can't take a known name, and a merge is proposed.
            let same = match (&name, vouched) {
                (Some(n), true) => same_name(conn, &o.scope, n)?,
                _ => Vec::new(),
            };
            let shown = match (&name, vouched) {
                (Some(n), true) if same.is_empty() => n.clone(),
                _ => addr.clone(),
            };
            let mut e = new_entity(o.scope.clone(), EntityKind::Person, shown, HEADERS);
            e.origins = o.origins.clone();
            insert_entity(conn, &e)?;
            header_alias(conn, o, &e.id, AliasKind::Email, &addr)?;
            // One proposal per newcomer, against the oldest match, so many senders with one
            // name make a list as long as they are, not its square.
            if let Some(other) = same.first() {
                conn.execute(
                    "INSERT OR IGNORE INTO memory_merges (id, a, b, reason, status, created_at) \
                     VALUES (?1, ?2, ?3, 'same_name', 'pending', ?4)",
                    params![dn_core::Id::new().to_string(), e.id, other, now_ms()],
                )?;
            }
            e
        }
        1 => {
            let e = people.remove(0);
            header_alias(conn, o, &e.id, AliasKind::Email, &addr)?;
            e
        }
        _ => {
            out.ambiguous
                .push((addr, people.into_iter().map(|e| e.id).collect()));
            return Ok(());
        }
    };
    out.entities.push(person.id.clone());
    if let Some(n) = &name {
        if !vouched {
            refuse(out, &addr, Refusable::NameAlias, RefusedWhy::NotVouched);
        } else {
            // Kept as an alias even when it's the entity's name, so the name has a source
            // and goes with it when that mail is forgotten.
            if is_removed(conn, &removed_key_alias(&o.scope, AliasKind::Name, n))? {
                refuse(out, &addr, Refusable::NameAlias, RefusedWhy::RemovedByYou);
            } else {
                header_alias(conn, o, &person.id, AliasKind::Name, n)?;
            }
        }
    }
    let Some(rd) = p.registrable_domain.as_deref() else {
        return Ok(());
    };
    if !vouched {
        refuse(out, &addr, Refusable::DomainAlias, RefusedWhy::NotVouched);
        refuse(out, &addr, Refusable::WorksAt, RefusedWhy::NotVouched);
        return Ok(());
    }
    let Some(rd) = normalize_domain(rd) else {
        refuse(out, &addr, Refusable::DomainAlias, RefusedWhy::BadDomain);
        return Ok(());
    };
    let addr_domain = addr.split_once('@').map_or("", |(_, d)| d);
    if !(addr_domain == rd || addr_domain.ends_with(&format!(".{rd}"))) {
        refuse(
            out,
            &addr,
            Refusable::DomainAlias,
            RefusedWhy::DomainMismatch,
        );
        return Ok(());
    }
    if is_shared_mail_domain(&rd) {
        refuse(
            out,
            &addr,
            Refusable::DomainAlias,
            RefusedWhy::SharedMailDomain,
        );
        refuse(out, &addr, Refusable::WorksAt, RefusedWhy::SharedMailDomain);
        return Ok(());
    }
    let mut orgs: Vec<Entity> = matching_alias(conn, &o.scope, AliasKind::Domain, &rd)?
        .into_iter()
        .filter(|e| e.kind == EntityKind::Organisation)
        .collect();
    let org = match orgs.len() {
        0 => {
            if is_removed(conn, &removed_key_alias(&o.scope, AliasKind::Domain, &rd))? {
                refuse(out, &addr, Refusable::DomainAlias, RefusedWhy::RemovedByYou);
                return Ok(());
            }
            let mut e = new_entity(
                o.scope.clone(),
                EntityKind::Organisation,
                rd.clone(),
                HEADERS,
            );
            e.origins = o.origins.clone();
            insert_entity(conn, &e)?;
            header_alias(conn, o, &e.id, AliasKind::Domain, &rd)?;
            e
        }
        1 => {
            let e = orgs.remove(0);
            header_alias(conn, o, &e.id, AliasKind::Domain, &rd)?;
            e
        }
        _ => {
            out.ambiguous
                .push((rd, orgs.into_iter().map(|e| e.id).collect()));
            return Ok(());
        }
    };
    header_works_at(conn, o, &person, &org)
}

fn header_works_at(
    conn: &Connection,
    o: &Observation,
    person: &Entity,
    org: &Entity,
) -> Result<()> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM memory_links WHERE kind = 'works_at' AND entity_id = ?1 \
             AND other_id = ?2 AND status IN ('active','pending')",
            params![person.id, org.id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        add_origins(conn, "memory_links", &id, &o.origins)?;
        return add_source(conn, &id, &o.source);
    }
    let again = is_removed(
        conn,
        &removed_key_link(LinkKind::WorksAt, &person.id, Some(&org.id)),
    )?;
    let now = now_ms();
    insert_link(
        conn,
        &Link {
            id: dn_core::Id::new().to_string(),
            scope: o.scope.clone(),
            kind: LinkKind::WorksAt,
            entity_id: person.id.clone(),
            other_id: Some(org.id.clone()),
            target: None,
            item_id: None,
            due_at: None,
            // Removed by the person before: it comes back only as a suggestion.
            status: if again {
                Status::Pending
            } else {
                Status::Active
            },
            trust: Trust::OwnContent,
            third_party: false,
            created_by: HEADERS.into(),
            valid_from: now,
            valid_to: None,
            origins: o.origins.clone(),
            created_at: now,
            updated_at: now,
            sources: vec![o.source.clone()],
        },
    )
}

/// The other people (never the person's own entity) whose name or a name alias reads the
/// same ([`skeleton`]), oldest first.
fn same_name(conn: &Connection, scope: &Scope, name: &str) -> Result<Vec<String>> {
    let want = skeleton(name);
    let rows: Vec<(String, String)> = conn
        .prepare(
            "SELECT p.id, p.name FROM memory_entities p \
             WHERE p.scope = ?1 AND p.kind = 'person' AND p.is_self = 0 \
             UNION ALL SELECT p.id, a.value FROM memory_entities p JOIN memory_aliases a \
             ON a.entity_id = p.id AND a.kind = 'name' \
             WHERE p.scope = ?1 AND p.kind = 'person' AND p.is_self = 0 \
             ORDER BY 1",
        )?
        .query_map([scope.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut ids: Vec<String> = Vec::new();
    for (id, n) in rows {
        if skeleton(&n) == want && !ids.contains(&id) {
            ids.push(id);
        }
    }
    let mut dated = Vec::new();
    for id in ids {
        if let Some(e) = get_entity(conn, &id)? {
            dated.push((e.created_at, id));
        }
    }
    dated.sort();
    Ok(dated.into_iter().map(|(_, id)| id).collect())
}

// ---- the person's own changes

/// The person themselves: their name and addresses. Received mail never adds to it.
pub fn set_self(conn: &Connection, scope: Scope, name: &str, addresses: &[&str]) -> Result<Entity> {
    atomic(conn, || {
        if !enabled(conn)? {
            return Err(MemoryError::Off);
        }
        let name = name_value(name)?;
        let existing: Option<Entity> = conn
            .query_row(
                &format!(
                    "SELECT {ENTITY_COLS} FROM memory_entities WHERE is_self = 1 AND scope = ?1"
                ),
                [scope.to_string()],
                entity_from,
            )
            .optional()?;
        let e = match existing {
            Some(mut e) => {
                e.name = name;
                e.updated_at = now_ms();
                conn.execute(
                    "UPDATE memory_entities SET name = ?2, updated_at = ?3 WHERE id = ?1",
                    params![e.id, e.name, e.updated_at],
                )?;
                e
            }
            None => {
                let mut e = new_entity(scope, EntityKind::Person, name, USER);
                e.is_self = true;
                insert_entity(conn, &e)?;
                e
            }
        };
        for a in addresses {
            add_alias_inner(conn, &e, AliasKind::Email, a)?;
        }
        Ok(e)
    })
}

/// "Add person", "Add organisation", "Add project".
pub fn add_entity(conn: &Connection, scope: Scope, kind: EntityKind, name: &str) -> Result<Entity> {
    atomic(conn, || {
        if !enabled(conn)? {
            return Err(MemoryError::Off);
        }
        let e = new_entity(scope, kind, name_value(name)?, USER);
        insert_entity(conn, &e)?;
        Ok(e)
    })
}

/// The person renames an entity: the name is theirs now.
pub fn rename_entity(conn: &Connection, id: &str, name: &str) -> Result<Entity> {
    atomic(conn, || {
        let mut e = must_entity(conn, id)?;
        e.name = name_value(name)?;
        e.origins = Origins::new();
        e.created_by = USER.into();
        e.updated_at = now_ms();
        conn.execute(
            "UPDATE memory_entities SET name = ?2, origins = NULL, created_by = 'user', \
             updated_at = ?3 WHERE id = ?1",
            params![e.id, e.name, e.updated_at],
        )?;
        Ok(e)
    })
}

/// "Add alias".
pub fn add_alias(
    conn: &Connection,
    entity_id: &str,
    kind: AliasKind,
    value: &str,
) -> Result<Alias> {
    atomic(conn, || {
        if !enabled(conn)? {
            return Err(MemoryError::Off);
        }
        let e = must_entity(conn, entity_id)?;
        add_alias_inner(conn, &e, kind, value)
    })
}

fn add_alias_inner(conn: &Connection, e: &Entity, kind: AliasKind, value: &str) -> Result<Alias> {
    let value = alias_value(kind, value)?;
    if kind == AliasKind::Domain && e.kind != EntityKind::Organisation {
        return Err(MemoryError::Invalid(
            "only an organisation can have a domain".into(),
        ));
    }
    if kind == AliasKind::Domain && is_shared_mail_domain(&value) {
        return Err(MemoryError::Invalid(format!(
            "{value} is a shared mail provider's domain, so it can't name one organisation"
        )));
    }
    conn.execute(
        "DELETE FROM memory_map_removed WHERE what = ?1",
        [removed_key_alias(&e.scope, kind, &value)],
    )?;
    if let Some(a) = aliases_of(conn, &e.id)?
        .into_iter()
        .find(|a| a.kind == kind && a.value == value)
    {
        return Ok(a);
    }
    // An address or a domain names one entity. Names may repeat (two people called Dana):
    // a lookup by name says it's ambiguous instead.
    if kind != AliasKind::Name
        && let Some(other) = matching_alias(conn, &e.scope, kind, &value)?
            .into_iter()
            .find(|o| o.id != e.id)
    {
        return Err(MemoryError::AliasTaken {
            value,
            entity_id: other.id,
            name: other.name,
        });
    }
    let mut a = new_alias(&e.id, kind, value, USER);
    a.sources = vec![settings_source(&e.id)];
    insert_alias(conn, &a)?;
    Ok(a)
}

/// "Remove alias". One the mail made isn't made again.
pub fn remove_alias(conn: &Connection, alias_id: &str) -> Result<()> {
    atomic(conn, || {
        let a: Alias = conn
            .query_row(
                &format!("SELECT {ALIAS_COLS} FROM memory_aliases WHERE id = ?1"),
                [alias_id],
                alias_from,
            )
            .optional()?
            .ok_or_else(|| MemoryError::NotFound(alias_id.into()))?;
        let e = must_entity(conn, &a.entity_id)?;
        if a.created_by != USER {
            mark_removed(
                conn,
                &removed_key_alias(&e.scope, a.kind, &a.value),
                &a.origins,
            )?;
        }
        delete_alias_row(conn, &a.id)
    })
}

fn delete_alias_row(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("DELETE FROM memory_map_sources WHERE row_id = ?1", [id])?;
    conn.execute("DELETE FROM memory_aliases WHERE id = ?1", [id])?;
    tombstone(conn, id)
}

fn delete_link_row(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("DELETE FROM memory_map_sources WHERE row_id = ?1", [id])?;
    conn.execute("DELETE FROM memory_links WHERE id = ?1", [id])?;
    tombstone(conn, id)
}

fn check_shape(conn: &Connection, l: &NewLink) -> Result<Scope> {
    let e = must_entity(conn, &l.entity_id)?;
    let other = l
        .other_id
        .as_deref()
        .map(|o| must_entity(conn, o))
        .transpose()?;
    let bad = |why: &str| {
        Err(MemoryError::Invalid(format!(
            "a {} link {why}",
            l.kind.as_str()
        )))
    };
    use EntityKind as K;
    let ok = match l.kind {
        LinkKind::WorksAt => {
            e.kind == K::Person
                && other.as_ref().is_some_and(|o| o.kind == K::Organisation)
                && l.target.is_none()
        }
        LinkKind::MemberOf => {
            matches!(e.kind, K::Person | K::Organisation)
                && other.as_ref().is_some_and(|o| o.kind == K::Project)
                && l.target.is_none()
        }
        LinkKind::About => {
            e.kind == K::Project
                && other.is_none()
                && l.target.as_deref().is_some_and(|t| !t.trim().is_empty())
        }
        LinkKind::OwesUser | LinkKind::OwedByUser => {
            matches!(e.kind, K::Person | K::Organisation) && other.is_none() && l.target.is_none()
        }
    };
    if !ok {
        return bad("doesn't fit these entities");
    }
    if let Some(item) = &l.item_id {
        let item_scope: Option<String> = conn
            .query_row(
                "SELECT scope FROM memory_items WHERE id = ?1",
                [item],
                |r| r.get(0),
            )
            .optional()?;
        match item_scope {
            None => return Err(MemoryError::NotFound(item.clone())),
            Some(sc) if sc != e.scope.to_string() => return bad("joins two scopes"),
            Some(_) => {}
        }
    }
    if other.as_ref().is_some_and(|o| o.scope != e.scope) {
        return bad("joins two scopes");
    }
    if e.is_self || other.as_ref().is_some_and(|o| o.is_self) {
        // The person's own links are their profile, not the map's.
        return bad("can't involve you");
    }
    Ok(e.scope)
}

fn link_row(scope: Scope, l: &NewLink) -> Link {
    let now = now_ms();
    Link {
        id: dn_core::Id::new().to_string(),
        scope,
        kind: l.kind,
        entity_id: l.entity_id.clone(),
        other_id: l.other_id.clone(),
        target: l.target.as_deref().map(|t| t.trim().to_owned()),
        item_id: l.item_id.clone(),
        due_at: l.due_at,
        status: Status::Active,
        trust: Trust::UserStated,
        third_party: false,
        created_by: USER.into(),
        valid_from: now,
        valid_to: None,
        origins: Origins::new(),
        created_at: now,
        updated_at: now,
        sources: l.source.iter().cloned().collect(),
    }
}

/// A link the person makes: active at once, trust 3.
pub fn link(conn: &Connection, l: NewLink) -> Result<Link> {
    atomic(conn, || {
        if !enabled(conn)? {
            return Err(MemoryError::Off);
        }
        let scope = check_shape(conn, &l)?;
        conn.execute(
            "DELETE FROM memory_map_removed WHERE what = ?1",
            [removed_key_link(
                l.kind,
                &l.entity_id,
                l.other_id.as_deref(),
            )],
        )?;
        let mut row = link_row(scope, &l);
        if row.sources.is_empty() {
            row.sources = vec![settings_source(&l.entity_id)];
        }
        insert_link(conn, &row)?;
        Ok(row)
    })
}

/// A link the model read in text: always pending. From someone else's content it is a
/// claim about its source (trust 0).
pub fn propose_link(conn: &Connection, s: LinkSuggestion) -> Result<Link> {
    atomic(conn, || {
        if !enabled(conn)? {
            return Err(MemoryError::Off);
        }
        if s.sources.is_empty() {
            return Err(MemoryError::Invalid(
                "a proposed link needs its sources".into(),
            ));
        }
        if !s.created_by.starts_with("model:") {
            return Err(MemoryError::Invalid(
                "a proposed link names the model that proposed it".into(),
            ));
        }
        if !s.origins.is_empty() && !s.third_party {
            return Err(MemoryError::Invalid(
                "a link from a connected service's content is a claim about it".into(),
            ));
        }
        writable(conn, &s.origins)?;
        let scope = check_shape(conn, &s.link)?;
        let mut row = link_row(scope, &s.link);
        row.status = Status::Pending;
        row.trust = if s.third_party {
            Trust::ThirdParty
        } else {
            Trust::OwnContent
        };
        row.third_party = s.third_party;
        row.created_by = s.created_by;
        row.origins = s.origins;
        row.sources = s.sources;
        insert_link(conn, &row)?;
        Ok(row)
    })
}

/// Keep a pending link: active, trust 2. A claim stays a claim.
pub fn keep_link(conn: &Connection, id: &str) -> Result<Link> {
    atomic(conn, || {
        let mut l = must_link(conn, id)?;
        if l.status != Status::Pending {
            return Err(MemoryError::Invalid(
                "only a waiting link can be kept".into(),
            ));
        }
        l.status = Status::Active;
        l.trust = Trust::UserConfirmed;
        l.updated_at = now_ms();
        conn.execute(
            "UPDATE memory_links SET status = 'active', trust = ?2, updated_at = ?3 WHERE id = ?1",
            params![l.id, l.trust as i64, l.updated_at],
        )?;
        Ok(l)
    })
}

/// Dismiss a pending link.
pub fn dismiss_link(conn: &Connection, id: &str) -> Result<()> {
    atomic(conn, || {
        let l = must_link(conn, id)?;
        if l.status != Status::Pending {
            return Err(MemoryError::Invalid(
                "only a waiting link can be dismissed".into(),
            ));
        }
        conn.execute(
            "UPDATE memory_links SET status = 'retracted', updated_at = ?2 WHERE id = ?1",
            params![l.id, now_ms()],
        )?;
        Ok(())
    })
}

/// "Remove" a link. One the mail made comes back only as a suggestion.
pub fn remove_link(conn: &Connection, id: &str) -> Result<()> {
    atomic(conn, || {
        let l = must_link(conn, id)?;
        if l.created_by == HEADERS {
            mark_removed(
                conn,
                &removed_key_link(l.kind, &l.entity_id, l.other_id.as_deref()),
                &l.origins,
            )?;
        }
        delete_link_row(conn, &l.id)
    })
}

/// Names `entity` as a memory item's subject (`None`: back to plain text).
pub fn set_subject_entity(conn: &Connection, item_id: &str, entity: Option<&str>) -> Result<()> {
    atomic(conn, || {
        if let Some(e) = entity {
            let e = must_entity(conn, e)?;
            let item_scope: Option<String> = conn
                .query_row(
                    "SELECT scope FROM memory_items WHERE id = ?1",
                    [item_id],
                    |r| r.get(0),
                )
                .optional()?;
            let item_scope = item_scope.ok_or_else(|| MemoryError::NotFound(item_id.into()))?;
            if item_scope != e.scope.to_string() {
                return Err(MemoryError::Invalid(
                    "a memory and the entity it's about must be in the same scope".into(),
                ));
            }
        }
        let n = conn.execute(
            "UPDATE memory_items SET subject_entity = ?2 WHERE id = ?1",
            params![item_id, entity],
        )?;
        if n == 0 {
            return Err(MemoryError::NotFound(item_id.into()));
        }
        Ok(())
    })
}

/// The memory items naming `entity` as their subject.
pub fn items_about(conn: &Connection, entity: &str) -> Result<Vec<String>> {
    Ok(conn
        .prepare("SELECT id FROM memory_items WHERE subject_entity = ?1 ORDER BY created_at, id")?
        .query_map([entity], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// "Keep separate" on a merge proposal.
pub fn keep_separate(conn: &Connection, proposal: &str) -> Result<()> {
    set_merge_status(conn, proposal, "separate")
}

/// "Dismiss" on a merge proposal.
pub fn dismiss_merge(conn: &Connection, proposal: &str) -> Result<()> {
    set_merge_status(conn, proposal, "dismissed")
}

fn set_merge_status(conn: &Connection, proposal: &str, status: &str) -> Result<()> {
    let n = conn.execute(
        "UPDATE memory_merges SET status = ?2 WHERE id = ?1 AND status = 'pending'",
        params![proposal, status],
    )?;
    if n == 0 {
        return Err(MemoryError::NotFound(proposal.into()));
    }
    Ok(())
}

// ---- delete, merge, undo

fn snapshot(conn: &Connection, id: &str) -> Result<DeletedEntity> {
    let entity = must_entity(conn, id)?;
    Ok(DeletedEntity {
        detail: EntityDetail {
            aliases: aliases_of(conn, id)?,
            links: links_where(conn, "entity_id = ?1 OR other_id = ?1", id)?,
            entity,
        },
        merges: merges_where(conn, "(a = ?1 OR b = ?1) AND status = 'pending'", Some(id))?,
        items: items_about(conn, id)?,
    })
}

fn drop_entity(conn: &Connection, d: &DeletedEntity) -> Result<()> {
    for a in &d.detail.aliases {
        delete_alias_row(conn, &a.id)?;
    }
    for l in &d.detail.links {
        delete_link_row(conn, &l.id)?;
    }
    conn.execute(
        "UPDATE memory_items SET subject_entity = NULL WHERE subject_entity = ?1",
        [&d.detail.entity.id],
    )?;
    conn.execute(
        "DELETE FROM memory_entities WHERE id = ?1",
        [&d.detail.entity.id],
    )?;
    // Removal records naming it by id go with it.
    conn.execute(
        "DELETE FROM memory_map_removed WHERE what LIKE 'link|%' AND instr(what, ?1) > 0",
        [&d.detail.entity.id],
    )?;
    tombstone(conn, &d.detail.entity.id)
}

/// Delete an entity with its aliases and links. The memories about it stay, their subject
/// as plain text (the owner's Q4). The copy restores it during the Undo window.
pub fn delete_entity(conn: &Connection, id: &str) -> Result<DeletedEntity> {
    atomic(conn, || {
        let d = snapshot(conn, id)?;
        drop_entity(conn, &d)?;
        Ok(d)
    })
}

fn forgotten(conn: &Connection, s: &Source) -> Result<bool> {
    let hit = |kind: &str, id: &str| -> Result<bool> {
        Ok(conn
            .query_row(
                "SELECT 1 FROM memory_forgotten WHERE kind = ?1 AND ref_id = ?2",
                params![kind, id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    };
    Ok(hit(s.kind.as_str(), &s.ref_id)?
        || match &s.conversation_id {
            Some(c) => hit("conversation", c)?,
            None => false,
        })
}

fn live_sources(conn: &Connection, sources: &[Source]) -> Result<Option<Vec<Source>>> {
    let mut kept = Vec::new();
    for s in sources {
        if !forgotten(conn, s)? {
            kept.push(s.clone());
        }
    }
    Ok((sources.is_empty() || !kept.is_empty()).then_some(kept))
}

/// Undo a delete. Aliases and links whose sources were forgotten since, or whose origin was
/// removed (`still_allowed`), don't come back. The entity itself is refused while memory is
/// off, when its scope is gone (`scope_exists`: the app knows which projects and add-ons
/// still exist), when its own origin was removed, or when the mail made it and nothing of
/// it is left.
pub fn restore_entity(
    conn: &Connection,
    d: &DeletedEntity,
    still_allowed: impl Fn(&Origins) -> bool,
    scope_exists: impl Fn(&Scope) -> bool,
) -> Result<Restored> {
    atomic(conn, || {
        restore_set(
            conn,
            std::slice::from_ref(d),
            &still_allowed,
            &scope_exists,
            true,
        )
    })
}

/// Restores several deleted entities together (Undo of "Delete all memories"), so links
/// between them come back. An entity that can't come back is reported in
/// [`Restored::left_out_entities`] instead of failing the rest; with `strict`, it fails.
pub(crate) fn restore_set(
    conn: &Connection,
    ds: &[DeletedEntity],
    still_allowed: &dyn Fn(&Origins) -> bool,
    scope_exists: &dyn Fn(&Scope) -> bool,
    strict: bool,
) -> Result<Restored> {
    if !enabled(conn)? {
        return Err(MemoryError::Off);
    }
    let allowed = |o: &Origins| -> Result<bool> {
        if o.is_empty() {
            return Ok(true);
        }
        Ok(still_allowed(o)
            && match writable(conn, o) {
                Ok(()) => true,
                Err(MemoryError::OriginRemoved) => false,
                Err(e) => return Err(e),
            })
    };
    let mut out = Restored::default();
    let mut back = Vec::new();
    for d in ds {
        if !scope_exists(&d.detail.entity.scope) {
            // Its project (or add-on) was deleted since: it has nowhere to come back to.
            if strict {
                return Err(MemoryError::ScopeGone(d.detail.entity.scope.to_string()));
            }
            out.left_out_entities.push(d.detail.entity.id.clone());
            continue;
        }
        if !allowed(&d.detail.entity.origins)? {
            if strict {
                return Err(MemoryError::OriginRemoved);
            }
            out.left_out_entities.push(d.detail.entity.id.clone());
            continue;
        }
        let mut aliases = Vec::new();
        for a in &d.detail.aliases {
            if !allowed(&a.origins)? {
                out.left_out_aliases.push(a.id.clone());
                continue;
            }
            match live_sources(conn, &a.sources)? {
                Some(sources) => aliases.push(Alias {
                    sources,
                    ..a.clone()
                }),
                None => out.left_out_aliases.push(a.id.clone()),
            }
        }
        let had = !d.detail.aliases.is_empty() || !d.detail.links.is_empty();
        if d.detail.entity.created_by == HEADERS && had && aliases.is_empty() {
            // Everything the mail said about it is gone: an empty shell isn't brought back.
            if strict {
                return Err(MemoryError::SourcesGone);
            }
            out.left_out_entities.push(d.detail.entity.id.clone());
            continue;
        }
        insert_entity(conn, &d.detail.entity)?;
        for a in aliases {
            insert_alias(conn, &a)?;
        }
        if d.detail.entity.created_by == HEADERS {
            // Its name may have come from a mail forgotten since: only what came back names it.
            rename_from_aliases(conn, &d.detail.entity.id)?;
        }
        back.push(d);
    }
    // Links, merges and subjects once every entity that comes back is there.
    for d in &back {
        for l in &d.detail.links {
            if get_link(conn, &l.id)?.is_some() || out.left_out_links.contains(&l.id) {
                continue; // a link between two restored entities is in both copies
            }
            let ends_exist = get_entity(conn, &l.entity_id)?.is_some()
                && match &l.other_id {
                    Some(o) => get_entity(conn, o)?.is_some(),
                    None => true,
                };
            if !allowed(&l.origins)? || !ends_exist {
                out.left_out_links.push(l.id.clone());
                continue;
            }
            let Some(sources) = live_sources(conn, &l.sources)? else {
                out.left_out_links.push(l.id.clone());
                continue;
            };
            insert_link(
                conn,
                &Link {
                    sources,
                    ..l.clone()
                },
            )?;
        }
        for m in &d.merges {
            if get_entity(conn, &m.a)?.is_some() && get_entity(conn, &m.b)?.is_some() {
                conn.execute(
                    "INSERT OR IGNORE INTO memory_merges (id, a, b, reason, status, created_at) \
                     VALUES (?1, ?2, ?3, ?4, 'pending', ?5)",
                    params![m.id, m.a, m.b, m.reason, m.created_at],
                )?;
            }
        }
        for it in &d.items {
            conn.execute(
                "UPDATE memory_items SET subject_entity = ?2 WHERE id = ?1 AND subject_entity IS NULL",
                params![it, d.detail.entity.id],
            )?;
        }
    }
    out.left_out_links.sort();
    out.left_out_links.dedup();
    Ok(out)
}

/// Part of "Delete all memories": every entity outside add-on scopes, with its aliases,
/// links, waiting links and merge proposals. Returns copies for Undo.
pub(crate) fn delete_all(conn: &Connection) -> Result<(Vec<DeletedEntity>, Vec<RemovalRecord>)> {
    let ids: Vec<String> = conn
        .prepare(
            "SELECT id FROM memory_entities WHERE scope NOT LIKE 'addon:%' ORDER BY created_at, id",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    // Copies first, so each holds its links before any other delete takes them, and the
    // removal records that go with them, so an Undo puts back what the person removed.
    let copies = ids
        .iter()
        .map(|id| snapshot(conn, id))
        .collect::<Result<Vec<_>>>()?;
    let mut removed = Vec::new();
    {
        let mut st = conn.prepare("SELECT what, origins FROM memory_map_removed ORDER BY what")?;
        let rows: Vec<(String, Option<String>)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (what, origins) in rows {
            let goes = if what.starts_with("alias|") {
                !what.starts_with("alias|addon:")
            } else {
                ids.iter().any(|id| what.contains(id.as_str()))
            };
            if goes {
                removed.push(RemovalRecord {
                    what,
                    origins: origins_from(origins)?,
                });
            }
        }
    }
    for d in &copies {
        if get_entity(conn, &d.detail.entity.id)?.is_some() {
            let now = snapshot(conn, &d.detail.entity.id)?;
            drop_entity(conn, &now)?;
        }
    }
    for r in &removed {
        conn.execute("DELETE FROM memory_map_removed WHERE what = ?1", [&r.what])?;
    }
    Ok((copies, removed))
}

/// A record of something the person removed from what the mail made, kept by "Delete all
/// memories" for its Undo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovalRecord {
    pub what: String,
    #[serde(default)]
    pub origins: Origins,
}

/// Puts back removal records after an Undo, except those holding content of an origin
/// removed since. Returns how many were left out.
pub(crate) fn restore_removals(
    conn: &Connection,
    records: &[RemovalRecord],
    still_allowed: &dyn Fn(&Origins) -> bool,
) -> Result<usize> {
    let mut left_out = 0;
    for r in records {
        let ok = r.origins.is_empty()
            || (still_allowed(&r.origins)
                && match writable(conn, &r.origins) {
                    Ok(()) => true,
                    Err(MemoryError::OriginRemoved) => false,
                    Err(e) => return Err(e),
                });
        if ok {
            mark_removed(conn, &r.what, &r.origins)?;
        } else {
            left_out += 1;
        }
    }
    Ok(left_out)
}

/// The person merges `from` into `into`: its aliases, links and memories move, and `from`
/// goes. The copy undoes it ([`unmerge`]).
pub fn merge(conn: &Connection, from: &str, into: &str) -> Result<Merged> {
    atomic(conn, || {
        let a = must_entity(conn, from)?;
        let b = must_entity(conn, into)?;
        if a.id == b.id || a.kind != b.kind || a.scope != b.scope {
            return Err(MemoryError::Invalid(
                "only two entities of one kind and scope can be merged".into(),
            ));
        }
        if a.is_self {
            return Err(MemoryError::Invalid(
                "merge others into yourself, not the other way".into(),
            ));
        }
        let d = snapshot(conn, from)?;
        let mut moved = Vec::new();
        for al in &d.detail.aliases {
            let dup = aliases_of(conn, into)?
                .iter()
                .any(|x| x.kind == al.kind && x.value == al.value);
            if !dup {
                let mut copy = al.clone();
                copy.id = dn_core::Id::new().to_string();
                copy.entity_id = into.into();
                moved.push(copy);
            }
        }
        let mut relinked = Vec::new();
        for l in &d.detail.links {
            let mut copy = l.clone();
            copy.id = dn_core::Id::new().to_string();
            if copy.entity_id == from {
                copy.entity_id = into.into();
            }
            if copy.other_id.as_deref() == Some(from) {
                copy.other_id = Some(into.into());
            }
            if copy.other_id.as_deref() != Some(copy.entity_id.as_str()) {
                relinked.push(copy);
            }
        }
        drop_entity(conn, &d)?;
        for al in &moved {
            insert_alias(conn, al)?;
        }
        for l in &relinked {
            insert_link(conn, l)?;
        }
        for it in &d.items {
            conn.execute(
                "UPDATE memory_items SET subject_entity = ?2 WHERE id = ?1",
                params![it, into],
            )?;
        }
        conn.execute(
            "UPDATE memory_entities SET updated_at = ?2 WHERE id = ?1",
            params![into, now_ms()],
        )?;
        Ok(Merged {
            into: into.into(),
            from: d,
            moved_aliases: moved.into_iter().map(|a| a.id).collect(),
            moved_links: relinked.into_iter().map(|l| l.id).collect(),
        })
    })
}

/// Undo a merge: the copies moved into `into` go, and `from` comes back as it was.
pub fn unmerge(
    conn: &Connection,
    m: &Merged,
    still_allowed: impl Fn(&Origins) -> bool,
    scope_exists: impl Fn(&Scope) -> bool,
) -> Result<Restored> {
    atomic(conn, || {
        must_entity(conn, &m.into)?;
        for id in &m.moved_aliases {
            delete_alias_row(conn, id)?;
        }
        for id in &m.moved_links {
            delete_link_row(conn, id)?;
        }
        for it in &m.from.items {
            conn.execute(
                "UPDATE memory_items SET subject_entity = NULL WHERE id = ?1 AND subject_entity = ?2",
                params![it, m.into],
            )?;
        }
        restore_entity(conn, &m.from, still_allowed, scope_exists)
    })
}

// ---- forgetting, origins, delete all

/// Part of [`crate::forget`]: the source's rows go, then every alias or link the person
/// didn't make that has no source left, then every entity the mail made that has nothing left.
pub(crate) fn forget_sources(conn: &Connection, what: Forget<'_>) -> Result<()> {
    let touched: Vec<String> = match what {
        Forget::Conversation(c) => {
            let ids = conn
                .prepare(
                    "SELECT DISTINCT row_id FROM memory_map_sources WHERE conversation_id = ?1",
                )?
                .query_map([c], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            conn.execute(
                "DELETE FROM memory_map_sources WHERE conversation_id = ?1",
                [c],
            )?;
            ids
        }
        Forget::Source(k, r) => {
            let ids = conn
                .prepare("SELECT DISTINCT row_id FROM memory_map_sources WHERE kind = ?1 AND ref_id = ?2")?
                .query_map(params![k.as_str(), r], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            conn.execute(
                "DELETE FROM memory_map_sources WHERE kind = ?1 AND ref_id = ?2",
                params![k.as_str(), r],
            )?;
            ids
        }
    };
    for id in touched {
        let left: i64 = conn.query_row(
            "SELECT COUNT(*) FROM memory_map_sources WHERE row_id = ?1",
            [&id],
            |r| r.get(0),
        )?;
        if left > 0 {
            continue;
        }
        let alias_by: Option<String> = conn
            .query_row(
                "SELECT created_by FROM memory_aliases WHERE id = ?1",
                [&id],
                |r| r.get(0),
            )
            .optional()?;
        let link_by: Option<String> = conn
            .query_row(
                "SELECT created_by FROM memory_links WHERE id = ?1",
                [&id],
                |r| r.get(0),
            )
            .optional()?;
        if alias_by.is_some_and(|b| b != USER) {
            delete_alias_row(conn, &id)?;
        }
        if link_by.is_some_and(|b| b != USER) {
            delete_link_row(conn, &id)?;
        }
    }
    drop_empty_entities(conn)
}

/// A header-made entity whose name no alias backs takes its name from one that does (a name,
/// else an address, else a domain), with that alias's origins.
fn rename_from_aliases(conn: &Connection, id: &str) -> Result<()> {
    let backed: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM memory_entities e JOIN memory_aliases a \
             ON a.entity_id = e.id WHERE e.id = ?1 AND a.value = e.name COLLATE NOCASE)",
        [id],
        |r| r.get(0),
    )?;
    if backed {
        return Ok(());
    }
    let left: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT value, origins FROM memory_aliases WHERE entity_id = ?1 \
             ORDER BY CASE kind WHEN 'name' THEN 0 WHEN 'email' THEN 1 ELSE 2 END, created_at",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((value, origins)) = left {
        conn.execute(
            "UPDATE memory_entities SET name = ?2, origins = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, value, origins, now_ms()],
        )?;
    }
    Ok(())
}

/// Entities nobody made by hand that have no alias and no link left go; the others the mail
/// named take their name from an alias still there, so a forgotten mail's name doesn't stay.
fn drop_empty_entities(conn: &Connection) -> Result<()> {
    let named: Vec<(String, String)> = conn
        .prepare(
            "SELECT id, name FROM memory_entities e WHERE created_by = 'headers' AND is_self = 0 \
             AND NOT EXISTS (SELECT 1 FROM memory_aliases a WHERE a.entity_id = e.id \
                             AND a.value = e.name COLLATE NOCASE)",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, _) in named {
        rename_from_aliases(conn, &id)?;
    }
    let ids: Vec<String> = conn
        .prepare(
            "SELECT id FROM memory_entities e WHERE created_by != 'user' AND is_self = 0 \
             AND NOT EXISTS (SELECT 1 FROM memory_aliases a WHERE a.entity_id = e.id) \
             AND NOT EXISTS (SELECT 1 FROM memory_links l WHERE l.entity_id = e.id OR l.other_id = e.id)",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in ids {
        let d = snapshot(conn, &id)?;
        drop_entity(conn, &d)?;
    }
    Ok(())
}

/// Ids of `table`'s rows holding content `removal` applies to (as `store::matching`).
fn matching_rows(
    conn: &Connection,
    table: &str,
    key: &str,
    removal: &Removal,
) -> Result<Vec<String>> {
    let mut st = conn.prepare(&format!(
        "SELECT {key}, origins FROM {table} WHERE origins IS NOT NULL AND EXISTS \
         (SELECT 1 FROM json_each({table}.origins) WHERE json_each.key = ?1)"
    ))?;
    let rows: Vec<(String, Option<String>)> = st
        .query_map([removal.origin().as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for (id, o) in rows {
        if origins_from(o)?.matches(removal) {
            out.push(id);
        }
    }
    Ok(out)
}

fn forget_row_sources(conn: &Connection, row_id: &str) -> Result<()> {
    let sources: Vec<(String, String)> = conn
        .prepare("SELECT kind, ref_id FROM memory_map_sources WHERE row_id = ?1")?
        .query_map([row_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (kind, ref_id) in sources {
        if kind != SourceKind::Settings.as_str() {
            conn.execute(
                "INSERT OR IGNORE INTO memory_forgotten (kind, ref_id) VALUES (?1, ?2)",
                params![kind, ref_id],
            )?;
        }
    }
    Ok(())
}

/// Part of [`crate::remove_by_origin`]: every map row holding content of the removed origin.
/// Returns how many rows went.
pub(crate) fn remove_by_origin_rows(conn: &Connection, removal: &Removal) -> Result<usize> {
    let mut n = 0;
    for id in matching_rows(conn, "memory_aliases", "id", removal)? {
        forget_row_sources(conn, &id)?;
        delete_alias_row(conn, &id)?;
        n += 1;
    }
    for id in matching_rows(conn, "memory_links", "id", removal)? {
        forget_row_sources(conn, &id)?;
        delete_link_row(conn, &id)?;
        n += 1;
    }
    for id in matching_rows(conn, "memory_entities", "id", removal)? {
        let d = snapshot(conn, &id)?;
        for a in &d.detail.aliases {
            forget_row_sources(conn, &a.id)?;
        }
        for l in &d.detail.links {
            forget_row_sources(conn, &l.id)?;
        }
        drop_entity(conn, &d)?;
        n += 1;
    }
    for what in matching_rows(conn, "memory_map_removed", "what", removal)? {
        conn.execute("DELETE FROM memory_map_removed WHERE what = ?1", [&what])?;
        n += 1;
    }
    drop_empty_entities(conn)?;
    Ok(n)
}

/// The origins in the map's rows (for [`crate::origins_present`]).
pub(crate) fn origins_in_rows(conn: &Connection) -> rusqlite::Result<Origins> {
    let mut all = Origins::new();
    for t in [
        "memory_entities",
        "memory_aliases",
        "memory_links",
        "memory_map_removed",
    ] {
        let mut st = conn.prepare(&format!(
            "SELECT origins FROM {t} WHERE origins IS NOT NULL"
        ))?;
        for stored in st.query_map([], |r| r.get::<_, Option<String>>(0))? {
            all = all.union(&origins_from(stored?)?);
        }
    }
    Ok(all)
}

/// The map's tables, for "Delete all local data".
pub(crate) const TABLES: [&str; 6] = [
    "memory_map_sources",
    "memory_merges",
    "memory_links",
    "memory_aliases",
    "memory_entities",
    "memory_map_removed",
];

/// An add-on's own entities, when its memory goes.
pub(crate) fn delete_scope(conn: &Connection, scope: &Scope) -> Result<()> {
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM memory_entities WHERE scope = ?1")?
        .query_map([scope.to_string()], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in ids {
        let d = snapshot(conn, &id)?;
        drop_entity(conn, &d)?;
    }
    let prefix = format!("alias|{scope}|");
    conn.execute(
        "DELETE FROM memory_map_removed WHERE substr(what, 1, length(?1)) = ?1",
        [prefix],
    )?;
    Ok(())
}

/// Every entity with its aliases and links, for Export.
pub(crate) fn export_entities(conn: &Connection) -> Result<Vec<EntityDetail>> {
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM memory_entities ORDER BY created_at, id")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    ids.iter()
        .map(|id| entity(conn, id)?.ok_or_else(|| MemoryError::NotFound(id.clone())))
        .collect()
}

/// Test seam for the no-leftovers test: one entity, alias, link, source and removal record,
/// each holding `text` and tagged with `origin`.
#[cfg(any(test, feature = "test-seams"))]
pub(crate) fn seed_sentinel(
    conn: &Connection,
    origin: &dn_core::origin::OriginId,
    text: &str,
    at: i64,
) -> Result<()> {
    let origins = Origins::one(
        origin.clone(),
        dn_core::origin::Stamp {
            generation: 0,
            first_at_ms: at,
        },
    );
    let mut person = new_entity(Scope::Account, EntityKind::Person, text.to_owned(), HEADERS);
    let source = Source {
        kind: SourceKind::Message,
        ref_id: format!("seed-map-{}", person.id),
        conversation_id: None,
        title: text.to_owned(),
        at,
        quote: None,
    };
    person.origins = origins.clone();
    insert_entity(conn, &person)?;
    let mut project = new_entity(
        Scope::Account,
        EntityKind::Project,
        text.to_owned(),
        HEADERS,
    );
    project.origins = origins.clone();
    insert_entity(conn, &project)?;
    let mut a = new_alias(&person.id, AliasKind::Name, text.to_owned(), HEADERS);
    a.origins = origins.clone();
    a.sources = vec![source.clone()];
    insert_alias(conn, &a)?;
    let mut l = link_row(
        Scope::Account,
        &NewLink {
            kind: LinkKind::About,
            entity_id: project.id.clone(),
            other_id: None,
            target: Some(text.to_owned()),
            item_id: None,
            due_at: None,
            source: Some(source),
        },
    );
    l.created_by = HEADERS.into();
    l.origins = origins.clone();
    insert_link(conn, &l)?;
    mark_removed(
        conn,
        &removed_key_alias(&Scope::Account, AliasKind::Name, text),
        &origins,
    )
}

#[cfg(test)]
mod tests;
