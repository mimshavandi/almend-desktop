//! The Node's licence (ADR-0014 §9a, #377): an Almend Mesh or trial licence, checked offline.
//!
//! - The licence file is kept in the Node's secret store (ADR-0013 §6), with the latest time
//!   the Node has seen, so moving the clock back never buys time ([`dn_licence::checked_now`]).
//! - It's checked when the Node starts and again at least once a day, and at the moment it
//!   ends. Nothing is ever sent anywhere.
//! - Without a licence, or with one that can't be used, the Node doesn't start and pairing
//!   refuses. A licence that ended keeps the Node answering devices' status requests so
//!   they can say why, but it doesn't sync, run jobs or pair.
//!   Nothing is locked or deleted.

use std::sync::RwLock;

use dn_licence::{Kind, Licence, PublicKey, Status, Withdrawals};
use dn_secrets::{Secret, SecretId, SecretStore};
use serde::{Deserialize, Serialize};

/// Where the licence file is kept in the secret store.
pub fn licence_id() -> SecretId {
    SecretId::device("licence")
}

/// The latest time (Unix seconds) the Node has seen while checking its licence.
pub fn seen_id() -> SecretId {
    SecretId::device("licence.seen")
}

/// The newest list of withdrawn licences and revoked keys this Node has (ADR-0041 §2.4).
pub fn withdrawn_id() -> SecretId {
    SecretId::device("licence.withdrawn")
}

/// The token that fetches a paid licence's renewals from the licence service (ADR-0041 §4.4).
pub fn refresh_id() -> SecretId {
    SecretId::device("licence.refresh")
}

/// What the licence service last said about the subscription, for the Plan screen.
pub fn subscription_id() -> SecretId {
    SecretId::device("licence.subscription")
}

/// The paid plan's name, as people read it (ADR-0041). Licence files keep the kind `pro`.
pub const PLAN_NAME: &str = "Almend Mesh";

/// A paid licence is refreshed by itself once it is this close to its end: 30 days.
pub const REFRESH_WITHIN_SECS: i64 = 30 * 86_400;

/// The Node refreshes by itself at most this often: once a day, with some slack.
pub const REFRESH_EVERY_SECS: i64 = 20 * 3_600;

/// Text from the licence service or a licence file, made safe to print and show: no control
/// characters (terminal escapes) and no characters that reorder or hide text.
pub fn printable(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

/// How often the licence is checked while the Node runs.
pub const CHECK_SECS: i64 = 86_400;

/// Where to get a licence, in every message that asks for one.
pub const GET_ONE: &str = "Get one at almend.ai";

/// The keys this build trusts. Tests use their own key.
pub fn trusted() -> &'static [PublicKey] {
    #[cfg(not(test))]
    {
        dn_licence::TRUSTED
    }
    #[cfg(test)]
    {
        test_key::keys()
    }
}

/// Reads and checks the licence at `now` (Unix seconds), and records the time seen.
///
/// `recorded` is the newest time the Node already records elsewhere (a device's last sync,
/// see [`newest_recorded`]); the clock can't go back past it even if `licence.seen` is
/// deleted.
pub fn check(
    store: &dyn SecretStore,
    keys: &[PublicKey],
    now: i64,
    recorded: Option<i64>,
) -> Status {
    let text = match store.get(&licence_id()) {
        Ok(Some(t)) => t,
        Ok(None) => return Status::Missing,
        Err(e) => {
            return Status::Unusable {
                reason: format!("the secret store couldn't be read ({e})"),
            };
        }
    };
    let withdrawals = match read_withdrawals(store, keys) {
        Ok(w) => w,
        Err(reason) => return Status::Unusable { reason },
    };
    let licence = match dn_licence::verify_with(text.expose().as_bytes(), keys, &withdrawals) {
        Ok(l) => l,
        Err(e) => return Status::unusable(&e),
    };
    let stored = match read_seen(store) {
        Ok(s) => s,
        Err(reason) => return Status::Unusable { reason },
    };
    let seen = later(stored, recorded);
    let at = match dn_licence::checked_now(now, seen) {
        Ok(t) => t,
        Err(e) => return Status::unusable(&e),
    };
    if stored != Some(at)
        && let Err(e) = store.set(&seen_id(), &Secret::new(at.to_string()))
    {
        return Status::Unusable {
            reason: format!("the secret store couldn't be written ({e})"),
        };
    }
    licence.status(dn_licence::NODE, at)
}

/// The latest time seen, as the secret store keeps it. Absent is fine (a first start); a
/// value that isn't a time is not: it would reset the clock guard, so it makes the licence
/// unusable until it is put right.
fn read_seen(store: &dyn SecretStore) -> Result<Option<i64>, String> {
    match store.get(&seen_id()) {
        Ok(None) => Ok(None),
        Ok(Some(s)) => s.expose().trim().parse::<i64>().map(Some).map_err(|_| {
            "the record of the latest time seen is damaged; restore it from a backup, or remove \
             `licence.seen` from the secret store with the clock correct"
                .to_owned()
        }),
        Err(e) => Err(format!("the secret store couldn't be read ({e})")),
    }
}

fn later(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.max(y)),
        (x, y) => x.or(y),
    }
}

/// The newest time (Unix seconds) the Node's own records show: a device's last sync. It is
/// the floor under the clock when `licence.seen` is missing.
pub fn newest_recorded(conn: &dn_store::Connection) -> Option<i64> {
    dn_sync::devices::DeviceList::all(conn)
        .ok()?
        .into_iter()
        .filter_map(|d| d.last_synced_at)
        .max()
        .map(|ms| ms / 1000)
}

/// Same, from the Node's database file if it exists (before the Node has opened it).
pub fn newest_recorded_in(db: &std::path::Path) -> Option<i64> {
    if !db.exists() {
        return None;
    }
    let conn = dn_store::open(
        db,
        &[dn_store::MigrationSet::new("sync", dn_sync::migrations())],
    )
    .ok()?;
    newest_recorded(&conn)
}

/// The withdrawal list kept in the store; none kept yet is an empty list. A list that can't be
/// read makes the licence unusable rather than being ignored: ignoring it would undo
/// withdrawals.
fn read_withdrawals(store: &dyn SecretStore, keys: &[PublicKey]) -> Result<Withdrawals, String> {
    match store.get(&withdrawn_id()) {
        Ok(None) => Ok(Withdrawals::empty()),
        Ok(Some(text)) => Withdrawals::read(text.expose().as_bytes(), keys).map_err(|e| {
            format!("{e}; remove `licence.withdrawn` from the secret store and refresh the licence")
        }),
        Err(e) => Err(format!("the secret store couldn't be read ({e})")),
    }
}

/// When a licence ends; `None` (never) is the latest.
fn end_key(l: &Licence) -> i64 {
    l.payload.expires_at.unwrap_or(i64::MAX)
}

/// Checks `text` and keeps it as the Node's licence. A file that doesn't check out, doesn't
/// include the Node, has ended, or ends before the licence in use (a trial over a paid
/// licence, say) is refused, and the licence kept before stays.
pub fn add(
    store: &dyn SecretStore,
    keys: &[PublicKey],
    text: &str,
    now: i64,
    recorded: Option<i64>,
) -> Result<String, String> {
    keep_checked(store, keys, text, now, recorded)
        .map(|m| printable(&m))
        .map_err(|e| printable(&e))
}

fn keep_checked(
    store: &dyn SecretStore,
    keys: &[PublicKey],
    text: &str,
    now: i64,
    recorded: Option<i64>,
) -> Result<String, String> {
    let withdrawals = read_withdrawals(store, keys)
        .map_err(|e| format!("That licence can't be checked: {e}. Nothing was changed."))?;
    let licence = dn_licence::verify_with(text.as_bytes(), keys, &withdrawals)
        .map_err(|e| format!("That licence can't be used: {e}. Nothing was changed."))?;
    let seen = later(read_seen(store)?, recorded);
    let at = dn_licence::checked_now(now, seen)
        .map_err(|e| format!("That licence can't be used: {e}. Nothing was changed."))?;
    match licence.status(dn_licence::NODE, at) {
        Status::Valid { .. } => {}
        Status::Ended { ended_at, .. } => {
            return Err(format!(
                "That licence ended on {}. Nothing was changed.",
                date(ended_at)
            ));
        }
        Status::Unusable { reason } => {
            return Err(format!(
                "That licence can't be used: {reason}. Nothing was changed."
            ));
        }
        Status::Missing => unreachable!("a checked licence is never missing"),
    }
    if let Some(current) = in_use(store, keys, &withdrawals, at)
        && end_key(&licence) < end_key(&current)
    {
        let until = current.payload.expires_at.map_or_else(
            || "with no end".to_owned(),
            |e| format!("until {}", date(e)),
        );
        return Err(format!(
            "That licence ends on {}, before the licence in use ({until}). Nothing was changed.",
            licence.payload.expires_at.map(date).unwrap_or_default()
        ));
    }
    store
        .set(&licence_id(), &Secret::new(text.to_owned()))
        .map_err(|e| format!("couldn't keep the licence in the secret store: {e}"))?;
    Ok(added(&licence, at))
}

/// The licence kept now, if it can still be used at `at`.
fn in_use(
    store: &dyn SecretStore,
    keys: &[PublicKey],
    withdrawals: &Withdrawals,
    at: i64,
) -> Option<Licence> {
    let text = store.get(&licence_id()).ok()??;
    let licence = dn_licence::verify_with(text.expose().as_bytes(), keys, withdrawals).ok()?;
    licence
        .status(dn_licence::NODE, at)
        .allows_use()
        .then_some(licence)
}

/// Keeps the token that fetches renewals. It is 32 bytes in hex, from the licence service.
pub fn keep_refresh_token(store: &dyn SecretStore, token: &str) -> Result<(), String> {
    let token = token.trim();
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("the licence service sent a refresh token that isn't one".into());
    }
    store
        .set(&refresh_id(), &Secret::new(token.to_owned()))
        .map_err(|e| format!("couldn't keep the refresh token in the secret store: {e}"))
}

/// The subscription's state, as the licence service reports it (ADR-0041 §4.4). Not signed:
/// it is shown, and never decides whether the Node may work. Only the licence does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionState {
    Active,
    Cancelled,
    PastDue,
    Ended,
}

/// What the licence service answers to a refresh.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RefreshAnswer {
    /// The newest licence file for the subscription. None for a refunded or withdrawn licence
    /// that hasn't ended: the service doesn't hand those out again.
    #[serde(default)]
    pub licence: Option<String>,
    /// The withdrawal list, as JSON.
    pub withdrawals: serde_json::Value,
    pub state: SubscriptionState,
    #[serde(default)]
    pub renews_at: Option<i64>,
    #[serde(default)]
    pub ends_at: Option<i64>,
    #[serde(default)]
    pub grace_until: Option<i64>,
}

/// What the Node keeps of the last refresh, for the Plan screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    pub state: SubscriptionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renews_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace_until: Option<i64>,
    /// When the licence service last answered, Unix seconds.
    pub checked_at: i64,
}

/// The last refresh's facts, if there was one.
pub fn subscription(store: &dyn SecretStore) -> Result<Option<Subscription>, String> {
    match store.get(&subscription_id()) {
        Ok(None) => Ok(None),
        Ok(Some(text)) => serde_json::from_str(text.expose())
            .map(Some)
            .map_err(|e| format!("the record of the last licence refresh is damaged ({e})")),
        Err(e) => Err(format!("the secret store couldn't be read ({e})")),
    }
}

/// Whether the Node should refresh by itself now: a refresh token is kept, and the licence in
/// use is a paid one from the licence service within [`REFRESH_WITHIN_SECS`] of its end (or
/// already in its last days of grace and ended).
pub fn refresh_due(store: &dyn SecretStore, keys: &[PublicKey], now: i64) -> bool {
    if !matches!(store.get(&refresh_id()), Ok(Some(_))) {
        return false;
    }
    if let Ok(Some(last)) = subscription(store)
        && (0..REFRESH_EVERY_SECS).contains(&now.saturating_sub(last.checked_at))
    {
        return false;
    }
    let Ok(Some(text)) = store.get(&licence_id()) else {
        return false;
    };
    let Ok(licence) = dn_licence::verify(text.expose().as_bytes(), keys) else {
        return false;
    };
    licence.issuing_key.is_some()
        && licence.payload.kind == Kind::Pro
        && licence
            .payload
            .expires_at
            .is_some_and(|end| end.saturating_sub(now) <= REFRESH_WITHIN_SECS)
}

/// Keeps what a refresh brought: the withdrawal list merged into the one kept, the newer
/// licence (through [`add`], so a licence that ends earlier is refused), and the
/// subscription's facts. Returns what to tell the person.
pub fn apply_refresh(
    store: &dyn SecretStore,
    keys: &[PublicKey],
    answer: &RefreshAnswer,
    now: i64,
    recorded: Option<i64>,
) -> Result<String, String> {
    keep_refresh(store, keys, answer, now, recorded)
        .map(|m| printable(&m))
        .map_err(|e| printable(&e))
}

fn keep_refresh(
    store: &dyn SecretStore,
    keys: &[PublicKey],
    answer: &RefreshAnswer,
    now: i64,
    recorded: Option<i64>,
) -> Result<String, String> {
    // The same clock check as a licence gets, so a clock moved ahead can't prune the list.
    let now = dn_licence::checked_now(now, later(read_seen(store)?, recorded))
        .map_err(|e| format!("The licence wasn't refreshed: {e}"))?;
    let list = serde_json::to_vec(&answer.withdrawals)
        .map_err(|e| format!("the licence service's withdrawal list can't be read ({e})"))?;
    let newer = Withdrawals::read(&list, keys).map_err(|e| e.to_string())?;
    let kept = read_withdrawals(store, keys)?;
    let merged = kept
        .merge(&newer, keys, now)
        .map_err(|e| e.to_string())?
        .to_bytes()
        .map_err(|e| e.to_string())?;
    let merged = String::from_utf8(merged).map_err(|e| e.to_string())?;
    store
        .set(&withdrawn_id(), &Secret::new(merged))
        .map_err(|e| format!("couldn't keep the withdrawal list in the secret store: {e}"))?;
    let facts = Subscription {
        state: answer.state,
        renews_at: answer.renews_at,
        ends_at: answer.ends_at,
        grace_until: answer.grace_until,
        checked_at: now,
    };
    let facts = serde_json::to_string(&facts).map_err(|e| e.to_string())?;
    store
        .set(&subscription_id(), &Secret::new(facts))
        .map_err(|e| format!("couldn't keep the subscription's state in the secret store: {e}"))?;
    let Some(licence) = answer.licence.as_deref() else {
        // Only a refunded or withdrawn licence comes without a file, and it has ended.
        if answer.state != SubscriptionState::Ended {
            return Err(
                "The list of withdrawn licences was updated, but the licence service sent no \
                 licence for a subscription that hasn't ended."
                    .into(),
            );
        }
        return Ok(
            "The list of withdrawn licences and the subscription's state were updated. The \
             licence service sent no licence."
                .into(),
        );
    };
    let current = store
        .get(&licence_id())
        .map_err(|e| format!("the secret store couldn't be read ({e})"))?;
    if current.as_ref().map(|t| t.expose().trim()) == Some(licence.trim()) {
        return Ok("The licence is up to date.".into());
    }
    keep_checked(store, keys, licence, now, recorded).map_err(|e| {
        format!("The list of withdrawn licences and the subscription's state were updated. {e}")
    })
}

/// "Licence added: Almend Mesh, licensed to Jo Rivera until 31 Dec 2027." and the like.
fn added(l: &Licence, now: i64) -> String {
    let p = &l.payload;
    match (p.kind, p.expires_at) {
        (Kind::Trial, Some(end)) => format!(
            "Trial licence added: {} days, until {}.",
            days_left(now, end),
            date(end)
        ),
        (kind, Some(end)) => format!(
            "Licence added: {}, licensed to {} until {}.",
            kind_name(kind),
            p.licensee,
            date(end)
        ),
        (kind, None) => format!(
            "Licence added: {}, licensed to {}.",
            kind_name(kind),
            p.licensee
        ),
    }
}

/// Why the Node won't start, or `None` when it may: a licence that ended starts in
/// status-only mode.
pub fn refusal_to_start(status: &Status, store_label: &str) -> Option<String> {
    match status {
        Status::Valid { .. } | Status::Ended { .. } => None,
        Status::Missing => Some(format!(
            "The Node is part of {PLAN_NAME}, and this Node has no licence. Add an {PLAN_NAME} or \
             trial licence with `dn node licence add --data-dir <dir> <file>`. {GET_ONE}. Nothing on \
             this Node was changed."
        )),
        Status::Unusable { reason } => Some(format!(
            "The licence in {store_label} can't be used: {reason}. Add the file you got with \
             `dn node licence add --data-dir <dir> <file>`. Nothing on this Node was changed."
        )),
    }
}

/// What a device that asks to sync or pair is told while the licence doesn't allow it.
pub fn refusal(status: &Status) -> Option<String> {
    match status {
        Status::Valid { .. } => None,
        Status::Ended { .. } => Some("the Node's licence ended".into()),
        Status::Missing => Some("the Node has no licence".into()),
        Status::Unusable { reason } => Some(format!("the Node's licence can't be used: {reason}")),
    }
}

/// The line `dn node run` prints when the licence ended.
pub fn ended_notice(status: &Status) -> Option<String> {
    match status {
        Status::Ended { kind, ended_at, .. } => Some(format!(
            "dn node: this Node's {} licence ended on {}. It answers your devices but doesn't \
             sync or run jobs. Add a new licence with `dn node licence add --data-dir <dir> \
             <file>`. Your data on the Node is kept, and `dn node delete-all` still works.",
            kind_name(*kind),
            date(*ended_at)
        )),
        _ => None,
    }
}

/// Seconds until the next check: a day, or sooner when the licence ends sooner.
pub fn next_check_in(status: &Status, now: i64) -> i64 {
    match status {
        Status::Valid {
            expires_at: Some(end),
            ..
        } => (end - now).clamp(1, CHECK_SECS),
        _ => CHECK_SECS,
    }
}

/// The licence's state as the Node keeps it while running.
pub struct Gate {
    status: RwLock<Status>,
    /// The person asked for a refresh (`dn node licence refresh`, the Plan screen).
    refresh_asked: std::sync::atomic::AtomicBool,
    /// When the Node last tried a refresh by itself, so a service that fails isn't asked at
    /// every turn of the loop.
    last_try: std::sync::atomic::AtomicI64,
}

impl Gate {
    pub fn new(status: Status) -> Self {
        Self {
            status: RwLock::new(status),
            refresh_asked: std::sync::atomic::AtomicBool::new(false),
            last_try: std::sync::atomic::AtomicI64::new(i64::MIN),
        }
    }

    /// Asks the licence loop to refresh at its next turn.
    pub fn ask_refresh(&self) {
        self.refresh_asked
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether a refresh was asked for since the last time this was called.
    pub fn take_refresh_asked(&self) -> bool {
        self.refresh_asked
            .swap(false, std::sync::atomic::Ordering::SeqCst)
    }

    /// Records a refresh the Node tries by itself at `now`; false if it tried less than
    /// [`REFRESH_EVERY_SECS`] ago.
    pub fn try_refresh_at(&self, now: i64) -> bool {
        let last = self.last_try.load(std::sync::atomic::Ordering::SeqCst);
        if (0..REFRESH_EVERY_SECS).contains(&now.saturating_sub(last)) {
            return false;
        }
        self.last_try
            .store(now, std::sync::atomic::Ordering::SeqCst);
        true
    }

    pub fn get(&self) -> Status {
        self.status
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn set(&self, status: Status) {
        *self.status.write().unwrap_or_else(|p| p.into_inner()) = status;
    }

    /// Why sync and pairing are refused right now, if they are.
    pub fn refusal(&self) -> Option<String> {
        refusal(&self.get())
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Trial => "trial",
        Kind::Founding => "founding",
        Kind::Pro => PLAN_NAME,
        Kind::Alpha => "alpha",
    }
}

fn days_left(now: i64, end: i64) -> i64 {
    (end - now + 86_399).max(0) / 86_400
}

/// "30 Nov 2026" (UTC), without a date library.
pub fn date(unix: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = unix.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{day} {} {year}", MONTHS[(month - 1) as usize])
}

/// A key made for this test run only; never stored or printed.
#[cfg(test)]
pub mod test_key {
    use std::sync::OnceLock;

    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
    use dn_licence::{Kind, Payload, PublicKey};

    struct Key {
        pair: Ed25519KeyPair,
        public: [PublicKey; 1],
    }

    fn key() -> &'static Key {
        static KEY: OnceLock<Key> = OnceLock::new();
        KEY.get_or_init(|| {
            let pair = Ed25519KeyPair::generate().unwrap();
            let ed25519 = pair.public_key().as_ref().try_into().unwrap();
            Key {
                pair,
                public: [PublicKey {
                    id: "test",
                    ed25519,
                }],
            }
        })
    }

    pub fn keys() -> &'static [PublicKey] {
        &key().public
    }

    /// A licence file signed with the test key.
    pub fn file(
        kind: Kind,
        entitlements: &[&str],
        issued_at: i64,
        expires_at: Option<i64>,
    ) -> String {
        let payload = Payload {
            issue_id: "T-1".into(),
            licensee: "Jo Rivera".into(),
            kind,
            entitlements: entitlements.iter().map(|e| (*e).to_owned()).collect(),
            issued_at,
            expires_at,
        };
        let sig = key()
            .pair
            .sign(&dn_licence::signing_bytes(&payload).unwrap());
        dn_licence::write_file(&payload, "test", sig.as_ref()).unwrap()
    }

    /// An Almend Mesh licence for the Node that ends far in the future.
    pub fn pro() -> String {
        file(Kind::Pro, &[dn_licence::NODE], 1_000_000_000, None)
    }

    /// When the test issuing key's certificate starts; it runs 90 days.
    pub const CERT_FROM: i64 = 1_790_000_000;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// An issuing key, certified by the test root, as the licence service would hold one.
    fn issuing() -> &'static (Ed25519KeyPair, String) {
        static ISSUING: OnceLock<(Ed25519KeyPair, String)> = OnceLock::new();
        ISSUING.get_or_init(|| {
            let pair = Ed25519KeyPair::generate().unwrap();
            let body = dn_licence::CertBody {
                id: "svc-test".into(),
                ed25519: hex(pair.public_key().as_ref()),
                not_before: CERT_FROM,
                not_after: CERT_FROM + dn_licence::chain::MAX_CERT_SECS,
                kinds: [
                    (Kind::Trial, dn_licence::chain::MAX_TRIAL_SECS),
                    (Kind::Pro, dn_licence::chain::MAX_PRO_SECS),
                ]
                .into(),
                may_withdraw: true,
            };
            let sig = key()
                .pair
                .sign(&dn_licence::chain::cert_signing_bytes(&body).unwrap());
            let cert = dn_licence::chain::write_cert(&body, "test", sig.as_ref()).unwrap();
            (pair, cert)
        })
    }

    /// A paid licence for the Node from the licence service's (test) issuing key.
    pub fn certified(issue_id: &str, issued_at: i64, expires_at: i64) -> String {
        let payload = Payload {
            issue_id: issue_id.into(),
            licensee: "jo@example.com".into(),
            kind: Kind::Pro,
            entitlements: vec![dn_licence::NODE.into()],
            issued_at,
            expires_at: Some(expires_at),
        };
        let (pair, cert) = issuing();
        let sig = pair.sign(&dn_licence::signing_bytes(&payload).unwrap());
        dn_licence::write_certified_file(&payload, cert, sig.as_ref()).unwrap()
    }

    /// The licence service's withdrawal list, withdrawing these issue ids.
    pub fn withdrawals(issue_ids: &[&str], issued_at: i64) -> serde_json::Value {
        let (pair, cert) = issuing();
        let body = dn_licence::WithdrawalBody {
            key: "svc-test".into(),
            withdrawn: issue_ids.iter().map(|id| (*id).to_owned()).collect(),
            issued_at,
        };
        let sig = pair.sign(&dn_licence::chain::withdrawal_signing_bytes(&body).unwrap());
        let cert = serde_json::from_str(cert).unwrap();
        let list =
            dn_licence::Withdrawals::write(&[], &[(cert, body, sig.as_ref().to_vec())]).unwrap();
        serde_json::from_slice(&list).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_secrets::MemoryStore;

    const T0: i64 = 1_795_000_000;
    const DAY: i64 = 86_400;

    fn store_with(text: &str) -> MemoryStore {
        let store = MemoryStore::new();
        store
            .set(&licence_id(), &Secret::new(text.to_owned()))
            .unwrap();
        store
    }

    #[test]
    fn no_licence_means_the_node_doesnt_start() {
        let store = MemoryStore::new();
        let status = check(&store, test_key::keys(), T0, None);
        assert_eq!(status, Status::Missing);
        let msg = refusal_to_start(&status, "the system keychain").unwrap();
        assert!(msg.starts_with("The Node is part of Almend Mesh"), "{msg}");
        assert!(msg.contains("dn node licence add"));
    }

    #[test]
    fn a_valid_licence_starts_and_records_the_time_seen() {
        let store = store_with(&test_key::file(
            Kind::Alpha,
            &["node"],
            T0,
            Some(T0 + 90 * DAY),
        ));
        let status = check(&store, test_key::keys(), T0 + DAY, None);
        assert!(status.allows_use());
        assert_eq!(refusal_to_start(&status, "x"), None);
        assert_eq!(refusal(&status), None);
        assert_eq!(
            store.get(&seen_id()).unwrap().unwrap().expose(),
            (T0 + DAY).to_string()
        );
        assert_eq!(next_check_in(&status, T0 + 89 * DAY + 3600), DAY - 3600);
        assert_eq!(next_check_in(&status, T0 + DAY), CHECK_SECS);
    }

    /// A `licence.seen` that isn't a time must not reset the clock guard: it makes the
    /// licence unusable, for the check and for adding one.
    #[test]
    fn a_damaged_record_of_the_time_seen_is_unusable_not_absent() {
        let text = test_key::file(Kind::Alpha, &["node"], T0, Some(T0 + 90 * DAY));
        let store = store_with(&text);
        store
            .set(&seen_id(), &Secret::new("not a time".to_owned()))
            .unwrap();
        let status = check(&store, test_key::keys(), T0 + DAY, None);
        let Status::Unusable { reason } = &status else {
            panic!("{status:?}");
        };
        assert!(reason.contains("damaged"), "{reason}");
        assert!(refusal_to_start(&status, "x").is_some());
        let err = add(&store, test_key::keys(), &text, T0 + DAY, None).unwrap_err();
        assert!(err.contains("damaged"), "{err}");
        // The damaged record is left as it is, not overwritten.
        assert_eq!(
            store.get(&seen_id()).unwrap().unwrap().expose(),
            "not a time"
        );
    }

    /// Deleting `licence.seen` alone doesn't buy time back: the newest time the Node's own
    /// records show is a floor under the clock.
    #[test]
    fn the_nodes_own_records_are_a_floor_under_the_clock() {
        let text = test_key::file(Kind::Alpha, &["node"], T0, Some(T0 + 90 * DAY));
        let store = store_with(&text);
        // No `licence.seen`, but a device synced a day after the clock now says.
        let synced = T0 + 3 * DAY;
        let status = check(&store, test_key::keys(), T0 + 2 * DAY, Some(synced));
        assert!(
            matches!(&status, Status::Valid { .. }),
            "within the allowed rollback the floor is used: {status:?}"
        );
        // The floor is what is recorded and what the licence is judged at.
        assert_eq!(
            store.get(&seen_id()).unwrap().unwrap().expose(),
            synced.to_string()
        );
        // A clock far behind the records is refused as a clock problem.
        let store = store_with(&text);
        let status = check(&store, test_key::keys(), T0 + DAY, Some(T0 + 10 * DAY));
        assert!(matches!(&status, Status::Unusable { .. }), "{status:?}");
        let err = add(
            &store_with(&text),
            test_key::keys(),
            &text,
            T0 + DAY,
            Some(T0 + 10 * DAY),
        )
        .unwrap_err();
        assert!(err.contains("date and time"), "{err}");
    }

    #[test]
    fn an_ended_licence_starts_in_status_only_mode() {
        let store = store_with(&test_key::file(Kind::Alpha, &["node"], T0, Some(T0 + DAY)));
        let status = check(&store, test_key::keys(), T0 + 2 * DAY, None);
        assert!(matches!(status, Status::Ended { .. }));
        assert_eq!(refusal_to_start(&status, "x"), None, "it starts");
        assert_eq!(refusal(&status).unwrap(), "the Node's licence ended");
        let notice = ended_notice(&status).unwrap();
        assert!(
            notice.contains("alpha licence ended on 19 Nov 2026"),
            "{notice}"
        );
        assert!(notice.contains("doesn't sync or run jobs"));
    }

    #[test]
    fn a_file_that_cant_be_used_stops_the_node_with_the_reason() {
        let mut text = test_key::pro();
        text = text.replace("Jo Rivera", "Someone else");
        let status = check(&store_with(&text), test_key::keys(), T0, None);
        let msg = refusal_to_start(&status, "the system keychain").unwrap();
        assert!(msg.contains("its signature doesn't match"), "{msg}");

        let other = test_key::file(Kind::Pro, &["some-addon"], T0, None);
        let status = check(&store_with(&other), test_key::keys(), T0, None);
        assert_eq!(
            refusal(&status).unwrap(),
            "the Node's licence can't be used: it doesn't include the Node"
        );
    }

    #[test]
    fn moving_the_clock_back_doesnt_bring_a_licence_back() {
        let store = store_with(&test_key::file(
            Kind::Alpha,
            &["node"],
            T0,
            Some(T0 + 10 * DAY),
        ));
        assert!(matches!(
            check(&store, test_key::keys(), T0 + 11 * DAY, None),
            Status::Ended { .. }
        ));
        // An hour back is still the latest time seen: still ended.
        assert!(matches!(
            check(&store, test_key::keys(), T0 + 11 * DAY - 3600, None),
            Status::Ended { .. }
        ));
        // Days back is refused outright.
        let status = check(&store, test_key::keys(), T0 + 2 * DAY, None);
        assert!(
            refusal(&status).unwrap().contains("clock is behind"),
            "{status:?}"
        );
    }

    #[test]
    fn adding_checks_the_file_first_and_keeps_the_old_one_otherwise() {
        let store = MemoryStore::new();
        let trial = test_key::file(Kind::Trial, &["node"], T0, Some(T0 + 14 * DAY));
        assert_eq!(
            add(&store, test_key::keys(), &trial, T0, None).unwrap(),
            "Trial licence added: 14 days, until 2 Dec 2026."
        );
        let ended = test_key::file(Kind::Pro, &["node"], T0 - 9 * DAY, Some(T0 - DAY));
        let err = add(&store, test_key::keys(), &ended, T0, None).unwrap_err();
        assert!(err.starts_with("That licence ended on"), "{err}");
        let err = add(&store, test_key::keys(), "junk", T0, None).unwrap_err();
        assert!(err.contains("Nothing was changed"), "{err}");
        assert_eq!(store.get(&licence_id()).unwrap().unwrap().expose(), trial);

        let pro = test_key::file(Kind::Pro, &["node"], T0, Some(T0 + 400 * DAY));
        assert_eq!(
            add(&store, test_key::keys(), &pro, T0, None).unwrap(),
            "Licence added: Almend Mesh, licensed to Jo Rivera until 23 Dec 2027."
        );
    }

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn answer(licence: &str, withdrawn: &[&str]) -> RefreshAnswer {
        RefreshAnswer {
            licence: Some(licence.to_owned()),
            withdrawals: test_key::withdrawals(withdrawn, T0),
            state: SubscriptionState::Active,
            renews_at: Some(T0 + 300 * DAY),
            ends_at: None,
            grace_until: None,
        }
    }

    #[test]
    fn a_licence_that_ends_earlier_than_the_one_in_use_is_refused() {
        let store = MemoryStore::new();
        let year = test_key::certified("P-1", T0, T0 + 379 * DAY);
        add(&store, test_key::keys(), &year, T0, None).unwrap();
        let trial = test_key::file(Kind::Trial, &["node"], T0, Some(T0 + 14 * DAY));
        let err = add(&store, test_key::keys(), &trial, T0, None).unwrap_err();
        assert!(err.contains("before the licence in use"), "{err}");
        assert_eq!(store.get(&licence_id()).unwrap().unwrap().expose(), year);
    }

    /// A refund answered with no file: the list still arrives, and the licence in use stops.
    #[test]
    fn a_refresh_without_a_licence_still_brings_the_withdrawals() {
        let store = MemoryStore::new();
        let file = test_key::certified("P-1", T0, T0 + 379 * DAY);
        add(&store, test_key::keys(), &file, T0, None).unwrap();
        let ended = RefreshAnswer {
            licence: None,
            state: SubscriptionState::Ended,
            renews_at: None,
            ..answer(&file, &["P-1"])
        };
        let parsed: RefreshAnswer = serde_json::from_value(serde_json::json!({
            "withdrawals": ended.withdrawals, "state": "ended"
        }))
        .unwrap();
        assert_eq!(parsed, ended);
        let said = apply_refresh(&store, test_key::keys(), &parsed, T0 + DAY, None).unwrap();
        assert!(said.ends_with("sent no licence."), "{said}");
        assert_eq!(store.get(&licence_id()).unwrap().unwrap().expose(), file);
        let status = check(&store, test_key::keys(), T0 + DAY, None);
        assert!(
            matches!(&status, Status::Unusable { reason } if reason.contains("withdrawn")),
            "{status:?}"
        );
        assert_eq!(
            subscription(&store).unwrap().unwrap().state,
            SubscriptionState::Ended
        );
        // No file for a subscription that hasn't ended is an error, not a refresh.
        let odd = RefreshAnswer {
            licence: None,
            ..answer(&file, &[])
        };
        let err = apply_refresh(&store, test_key::keys(), &odd, T0 + DAY, None).unwrap_err();
        assert!(err.contains("sent no licence"), "{err}");
    }

    #[test]
    fn a_withdrawn_licence_is_refused_and_stops_the_node() {
        let store = MemoryStore::new();
        let file = test_key::certified("P-1", T0, T0 + 379 * DAY);
        add(&store, test_key::keys(), &file, T0, None).unwrap();
        keep_refresh_token(&store, TOKEN).unwrap();
        // The refresh brings the same licence and a list that withdraws it (a refund).
        let said = apply_refresh(
            &store,
            test_key::keys(),
            &answer(&file, &["P-1"]),
            T0 + DAY,
            None,
        )
        .unwrap();
        assert_eq!(said, "The licence is up to date.");
        let status = check(&store, test_key::keys(), T0 + DAY, None);
        assert!(
            matches!(&status, Status::Unusable { reason } if reason.contains("withdrawn")),
            "{status:?}"
        );
        // Entering it again doesn't bring it back.
        let err = add(&store, test_key::keys(), &file, T0 + DAY, None).unwrap_err();
        assert!(err.contains("withdrawn"), "{err}");
        // A later refresh with a list that leaves it out doesn't either: withdrawals add up.
        apply_refresh(
            &store,
            test_key::keys(),
            &answer(&file, &[]),
            T0 + 2 * DAY,
            None,
        )
        .unwrap();
        let status = check(&store, test_key::keys(), T0 + 2 * DAY, None);
        assert!(matches!(status, Status::Unusable { .. }), "{status:?}");
    }

    #[test]
    fn a_refresh_keeps_the_renewal_and_the_subscriptions_state() {
        let store = MemoryStore::new();
        let first = test_key::certified("P-1", T0, T0 + 40 * DAY);
        add(&store, test_key::keys(), &first, T0, None).unwrap();
        assert!(!refresh_due(&store, test_key::keys(), T0), "no token yet");
        keep_refresh_token(&store, TOKEN).unwrap();
        assert!(!refresh_due(&store, test_key::keys(), T0), "40 days left");
        assert!(refresh_due(&store, test_key::keys(), T0 + 11 * DAY));

        let renewal = test_key::certified("P-2", T0 + 11 * DAY, T0 + 390 * DAY);
        let said = apply_refresh(
            &store,
            test_key::keys(),
            &answer(&renewal, &[]),
            T0 + 11 * DAY,
            None,
        )
        .unwrap();
        assert!(said.starts_with("Licence added: Almend Mesh"), "{said}");
        assert_eq!(store.get(&licence_id()).unwrap().unwrap().expose(), renewal);
        assert!(!refresh_due(&store, test_key::keys(), T0 + 11 * DAY));
        assert_eq!(
            subscription(&store).unwrap().unwrap(),
            Subscription {
                state: SubscriptionState::Active,
                renews_at: Some(T0 + 300 * DAY),
                ends_at: None,
                grace_until: None,
                checked_at: T0 + 11 * DAY,
            }
        );
    }

    #[test]
    fn a_licence_signed_by_hand_is_never_refreshed() {
        let store = store_with(&test_key::file(
            Kind::Pro,
            &["node"],
            T0,
            Some(T0 + 10 * DAY),
        ));
        keep_refresh_token(&store, TOKEN).unwrap();
        assert!(!refresh_due(&store, test_key::keys(), T0));
    }

    #[test]
    fn the_node_refreshes_by_itself_at_most_once_a_day() {
        let store = MemoryStore::new();
        add(
            &store,
            test_key::keys(),
            &test_key::certified("P-1", T0, T0 + 20 * DAY),
            T0,
            None,
        )
        .unwrap();
        keep_refresh_token(&store, TOKEN).unwrap();
        let file = store.get(&licence_id()).unwrap().unwrap();
        apply_refresh(
            &store,
            test_key::keys(),
            &answer(file.expose(), &[]),
            T0,
            None,
        )
        .unwrap();
        assert!(
            !refresh_due(&store, test_key::keys(), T0 + 3_600),
            "answered an hour ago"
        );
        assert!(refresh_due(&store, test_key::keys(), T0 + DAY));

        let gate = Gate::new(Status::Missing);
        assert!(gate.try_refresh_at(T0));
        assert!(
            !gate.try_refresh_at(T0 + 3_600),
            "a failed try isn't repeated at once"
        );
        assert!(gate.try_refresh_at(T0 + DAY));
    }

    #[test]
    fn a_refresh_that_brings_an_earlier_licence_says_what_was_kept() {
        let store = MemoryStore::new();
        let year = test_key::certified("P-1", T0, T0 + 379 * DAY);
        add(&store, test_key::keys(), &year, T0, None).unwrap();
        let shorter = test_key::certified("P-2", T0, T0 + 30 * DAY);
        let err =
            apply_refresh(&store, test_key::keys(), &answer(&shorter, &[]), T0, None).unwrap_err();
        assert!(
            err.starts_with(
                "The list of withdrawn licences and the subscription's state were updated."
            ),
            "{err}"
        );
        assert!(err.contains("before the licence in use"), "{err}");
        assert_eq!(store.get(&licence_id()).unwrap().unwrap().expose(), year);
        assert!(subscription(&store).unwrap().is_some());
    }

    #[test]
    fn a_refresh_with_the_clock_moved_back_is_refused() {
        let store = MemoryStore::new();
        let file = test_key::certified("P-1", T0, T0 + 379 * DAY);
        add(&store, test_key::keys(), &file, T0, None).unwrap();
        check(&store, test_key::keys(), T0 + 10 * DAY, None);
        let err =
            apply_refresh(&store, test_key::keys(), &answer(&file, &[]), T0, None).unwrap_err();
        assert!(err.starts_with("The licence wasn't refreshed"), "{err}");
        assert_eq!(subscription(&store).unwrap(), None);
    }

    #[test]
    fn text_from_outside_is_printed_without_escapes() {
        assert_eq!(printable("a\u{1b}]52;c;x\u{7}b\u{202e}c\n"), "a]52;c;xbc");
    }

    #[test]
    fn a_refresh_token_must_be_one() {
        let store = MemoryStore::new();
        assert!(keep_refresh_token(&store, "short").is_err());
        assert!(keep_refresh_token(&store, &"g".repeat(64)).is_err());
        assert_eq!(store.get(&refresh_id()).unwrap(), None);
    }

    #[test]
    fn dates_are_written_in_words() {
        assert_eq!(date(0), "1 Jan 1970");
        assert_eq!(date(951_782_400), "29 Feb 2000");
        assert_eq!(date(1_796_083_200), "1 Dec 2026");
    }
}
