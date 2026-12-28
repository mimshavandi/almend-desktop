//! The SQL of every table the sync code keeps (tables prefixed `sync_`), in one place.
//!
//! [`crate::migrations`] runs them as one migration set, in a fixed order, and a database
//! records how far it got by position in that list. So the list keeps every step, including
//! the tables only the paid sync engine (`commercial/crates/dn-sync-engine`) writes: a
//! database a build with that engine has opened stays valid in a build without it, and the
//! other way round. The tables alone hold no behaviour.

pub const INBOX_MIGRATION: &str = "
-- For each author, the highest change applied with no gaps (this device's vector).
CREATE TABLE sync_vector (
    author TEXT    PRIMARY KEY NOT NULL,
    seq    INTEGER NOT NULL
) WITHOUT ROWID;

-- Every change received or made here, by (author, seq), with the hash of its signed bytes:
-- duplicates (however they were sealed) are recognised, and a different signed change under
-- the same number is caught.
CREATE TABLE sync_seen (
    author TEXT    NOT NULL,
    seq    INTEGER NOT NULL,
    hash   BLOB    NOT NULL CHECK (length(hash) = 32),
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;

-- Received changes not applied yet, sealed as they arrived.
CREATE TABLE sync_inbox (
    author      TEXT    NOT NULL,
    seq         INTEGER NOT NULL,
    deps        TEXT    NOT NULL,
    hlc         INTEGER NOT NULL,
    envelope    BLOB    NOT NULL,
    received_at INTEGER NOT NULL,
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;

-- Authors whose changes are held (equivocation), until the user decides, with the evidence:
-- the conflicting envelope, which other devices can check against the first one (§9.3).
CREATE TABLE sync_held_authors (
    author   TEXT    PRIMARY KEY NOT NULL,
    reason   TEXT    NOT NULL,
    at       INTEGER NOT NULL,
    seq      INTEGER NOT NULL,
    evidence BLOB    NOT NULL
) WITHOUT ROWID;

-- This device's hybrid logical clock.
CREATE TABLE sync_clock (
    id  INTEGER PRIMARY KEY CHECK (id = 1),
    hlc INTEGER NOT NULL
);
";

pub const RECORDS_MIGRATION: &str = "
-- The write behind each synced field's current value: the hash of the value, and the change
-- that wrote it. A field whose value differs from its hash was edited here.
CREATE TABLE sync_fields (
    collection TEXT    NOT NULL,
    id         TEXT    NOT NULL,
    field      TEXT    NOT NULL,
    hash       BLOB    NOT NULL,
    author     TEXT    NOT NULL,
    seq        INTEGER NOT NULL,
    hlc        INTEGER NOT NULL,
    PRIMARY KEY (collection, id, field)
) WITHOUT ROWID;

-- Text written on two devices at once: the versions not shown, until someone picks one.
CREATE TABLE sync_conflicts (
    collection TEXT    NOT NULL,
    id         TEXT    NOT NULL,
    field      TEXT    NOT NULL,
    value      TEXT    NOT NULL,
    author     TEXT    NOT NULL,
    seq        INTEGER NOT NULL,
    hlc        INTEGER NOT NULL,
    PRIMARY KEY (collection, id, field, author, seq)
) WITHOUT ROWID;

-- Records deleted for good, by whom (tombstones are kept for good, §5).
CREATE TABLE sync_purged (
    collection TEXT    NOT NULL,
    id         TEXT    NOT NULL,
    author     TEXT    NOT NULL,
    seq        INTEGER NOT NULL,
    hlc        INTEGER NOT NULL,
    PRIMARY KEY (collection, id)
) WITHOUT ROWID;

-- How far dn-store's change log has been scanned.
CREATE TABLE sync_scan (
    id  INTEGER PRIMARY KEY CHECK (id = 1),
    rev INTEGER NOT NULL
);

-- This device's own envelopes, in order, to send (the log, §9.2).
CREATE TABLE sync_outbox (
    seq      INTEGER PRIMARY KEY NOT NULL,
    envelope BLOB    NOT NULL
);

-- Edits made here that a delete from another device dropped (§5).
CREATE TABLE sync_notices (
    n          INTEGER PRIMARY KEY AUTOINCREMENT,
    at         INTEGER NOT NULL,
    collection TEXT    NOT NULL,
    id         TEXT    NOT NULL,
    text       TEXT    NOT NULL
);
";

pub const RECORDS_MIGRATION_REMOVALS: &str = "
-- Whether this device has sent its earlier removals again to a Node that applies them.
CREATE TABLE sync_removals_resent (
    minor INTEGER PRIMARY KEY
) WITHOUT ROWID;
";

pub const SESSION_MIGRATION: &str = "
-- Every envelope made here or received, to pass on to devices that lack it.
CREATE TABLE sync_envelopes (
    author   TEXT    NOT NULL,
    seq      INTEGER NOT NULL,
    envelope BLOB    NOT NULL,
    PRIMARY KEY (author, seq)
) WITHOUT ROWID;
";

pub const AT_REST_MIGRATION: &str = "
-- The Node's synced records, sealed under the records key (§9.5).
CREATE TABLE sync_node_records (
    collection TEXT    NOT NULL,
    id         TEXT    NOT NULL,
    parent     TEXT,
    key_n      INTEGER NOT NULL,
    sealed     BLOB    NOT NULL,
    PRIMARY KEY (collection, id)
) WITHOUT ROWID;
CREATE INDEX sync_node_records_parent ON sync_node_records (collection, parent);
CREATE INDEX sync_node_records_key ON sync_node_records (key_n);

-- Which records keys are in use: `current` seals new writes; keys from `oldest` up may
-- still be in use while a rotation runs.
CREATE TABLE sync_records_key (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    current INTEGER NOT NULL,
    oldest  INTEGER NOT NULL
);
";

pub const SNAPSHOT_MIGRATION: &str = "
-- What each member said it has applied (author hex -> seq, as JSON), and when: the Node
-- drops envelopes every current member has applied (§9.2).
CREATE TABLE sync_acks (
    device TEXT    PRIMARY KEY NOT NULL,
    vector TEXT    NOT NULL,
    at     INTEGER NOT NULL
) WITHOUT ROWID;

-- Where the Node's log starts: for each author, the highest change dropped from it.
CREATE TABLE sync_log_start (
    author TEXT    PRIMARY KEY NOT NULL,
    seq    INTEGER NOT NULL
) WITHOUT ROWID;

-- The Node's latest snapshot, sealed, and the vector it covers (§9.4).
CREATE TABLE sync_snapshot (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    vector  TEXT    NOT NULL,
    sealed  BLOB    NOT NULL,
    made_at INTEGER NOT NULL
);
";

pub const PAUSE_MIGRATION: &str = "
-- The Node's pause switch, as the last applied pause message set it (one row).
-- `ordered_at` is the highest `signed_at` applied: an unpause no later than it is refused.
CREATE TABLE sync_pause (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    paused     INTEGER NOT NULL,
    ordered_at INTEGER NOT NULL,
    signer     TEXT    NOT NULL,
    signed_at  INTEGER NOT NULL
);
";

pub const NODE_CALL_MIGRATION: &str = "
-- The ids of calls answered in the last 20 minutes (ADR-0016 Amendment B, B4), per sender.
CREATE TABLE sync_call_seen (
    sender     TEXT    NOT NULL,
    id         BLOB    NOT NULL,
    expires_at INTEGER NOT NULL,
    -- 0 reserved at step 6, 1 answer delivered at step 8.
    delivered  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (sender, id)
);
CREATE INDEX sync_call_seen_expiry ON sync_call_seen (expires_at);
";

pub const SPACE_MIGRATION: &str = "
-- Each shared space's chain as its stewards signed it, in order (ADR-0035 §3).
CREATE TABLE sync_space_chain (
    space     BLOB    NOT NULL CHECK (length(space) = 16),
    n         INTEGER NOT NULL,
    bytes     BLOB    NOT NULL,
    signature BLOB    NOT NULL CHECK (length(signature) = 64),
    PRIMARY KEY (space, n)
) WITHOUT ROWID;
";

pub const SPACE_REQUEST_MIGRATION: &str = "
-- The steward's table of request nonces (ADR-0035 §3): a (signer, nonce) pair is used once,
-- and kept until the request expires. `refused` is the reason code of a refused request,
-- NULL for an answered one.
CREATE TABLE sync_space_request_nonces (
    space      BLOB    NOT NULL CHECK (length(space) = 16),
    signer     BLOB    NOT NULL CHECK (length(signer) = 16),
    nonce      BLOB    NOT NULL CHECK (length(nonce) = 16),
    expires_at INTEGER NOT NULL,
    refused    TEXT,
    PRIMARY KEY (space, signer, nonce)
) WITHOUT ROWID;
CREATE INDEX sync_space_request_nonces_expiry ON sync_space_request_nonces (expires_at);
";

pub const SPACE_REMOVAL_MIGRATION: &str = "
-- Removal requests this device sent that the chain hasn't carried out yet (ADR-0035 §6):
-- while one is live, this device delivers nothing to its target's devices and holds their
-- new changes. One row per request; a member's devices are read from the chain each time,
-- so a device the member gains meanwhile is covered too.
CREATE TABLE sync_space_pending_removals (
    space      BLOB    NOT NULL CHECK (length(space) = 16),
    request    BLOB    NOT NULL CHECK (length(request) = 32),
    member     BLOB    CHECK (length(member) = 16),
    device     BLOB    CHECK (length(device) = 16),
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (space, request),
    CHECK ((member IS NULL) <> (device IS NULL))
) WITHOUT ROWID;
";

pub const SPACE_MARKS_MIGRATION: &str = "
-- Urgent removal marks this device accepted (ADR-0035 Amendment A2), until the chain ends
-- them. `needs` is the role the mark required at its head, kept to judge it again.
CREATE TABLE sync_space_marks (
    space    BLOB    NOT NULL CHECK (length(space) = 16),
    request  BLOB    NOT NULL CHECK (length(request) = 32),
    author   BLOB    NOT NULL CHECK (length(author) = 16),
    seq      INTEGER NOT NULL,
    head_pos INTEGER NOT NULL,
    needs    TEXT    NOT NULL,
    member   BLOB    CHECK (length(member) = 16),
    device   BLOB    CHECK (length(device) = 16),
    PRIMARY KEY (space, request),
    CHECK ((member IS NULL) <> (device IS NULL))
) WITHOUT ROWID;
";

pub const SPACE_STANDBY_MIGRATION: &str = "
-- Takeover claims this device checked (ADR-0035 Amendment A1.2), with when it first saw each
-- on its own clock: a device follows a takeover only 24 hours after that.
-- One claim per standby and term: a later claim by the same standby in the same term
-- replaces the earlier one, and its wait starts again.
CREATE TABLE sync_space_claims (
    space      BLOB    NOT NULL CHECK (length(space) = 16),
    claim      BLOB    NOT NULL CHECK (length(claim) = 32),
    signer     BLOB    NOT NULL CHECK (length(signer) = 16),
    term       INTEGER NOT NULL,
    signed_at  INTEGER NOT NULL,
    first_seen INTEGER NOT NULL,
    bytes      BLOB    NOT NULL,
    signature  BLOB    NOT NULL CHECK (length(signature) = 64),
    PRIMARY KEY (space, claim),
    UNIQUE (space, signer, term)
) WITHOUT ROWID;
";

pub const SPACE_TAKEOVER_MIGRATION: &str = "
-- Entries of branches this device voided (ADR-0035 Amendment A1.4), with the position of the
-- last entry the branches share. A cutoff among them names its target and, for a role
-- change, the lower role: it holds the target until the winning chain writes the same
-- cutoff or dismisses it.
CREATE TABLE sync_space_voided (
    space  BLOB    NOT NULL CHECK (length(space) = 16),
    entry  BLOB    NOT NULL CHECK (length(entry) = 32),
    base   INTEGER NOT NULL,
    -- Whether the branch starts with a `Takeover`: at one position, that tells its signer.
    takeover INTEGER NOT NULL CHECK (takeover IN (0, 1)),
    member BLOB    CHECK (length(member) = 16),
    device BLOB    CHECK (length(device) = 16),
    role   TEXT,
    -- When this device kept it, by its own clock.
    kept_at INTEGER NOT NULL,
    PRIMARY KEY (space, entry),
    CHECK (member IS NULL OR device IS NULL)
) WITHOUT ROWID;

-- The takeovers this device followed, by position, with when it first saw each claim and
-- when it followed, on its own clock: the race closes 24 hours after following (A1.4).
CREATE TABLE sync_space_followed (
    space       BLOB    NOT NULL CHECK (length(space) = 16),
    pos         INTEGER NOT NULL,
    first_seen  INTEGER NOT NULL,
    followed_at INTEGER NOT NULL,
    PRIMARY KEY (space, pos)
) WITHOUT ROWID;
";

pub const SIGNED_MIGRATION: &str = "
-- The nonces of signed messages applied in the last 20 minutes (ADR-0014 §6a), every
-- message kind in one table: a pair (signer, nonce) is used once, whatever the label.
CREATE TABLE sync_signed_nonces (
    signer      TEXT    NOT NULL,
    nonce       BLOB    NOT NULL,
    recorded_at INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    PRIMARY KEY (signer, nonce)
);
CREATE INDEX sync_signed_nonces_signer_expiry ON sync_signed_nonces (signer, expires_at);
CREATE INDEX sync_signed_nonces_expiry ON sync_signed_nonces (expires_at);
";

pub const MEMBERSHIP_MIGRATION: &str = "
-- The membership chain as the Node signed it, in order (docs/design/dn-sync.md §8.2).
CREATE TABLE sync_membership (
    n         INTEGER PRIMARY KEY NOT NULL,
    bytes     BLOB    NOT NULL,
    signature BLOB    NOT NULL CHECK (length(signature) = 64)
);
";

pub const VERSIONS_MIGRATION: &str = "
CREATE TABLE sync_member_minor (
    device  TEXT    PRIMARY KEY NOT NULL,
    minor   INTEGER NOT NULL,
    seen_at INTEGER NOT NULL
);
CREATE TABLE sync_versions_on (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    on_at INTEGER NOT NULL
);
CREATE TABLE sync_versions_seen (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    seen_at INTEGER NOT NULL
);
";

/// On devices: the minors of the group's members as the Node last told them, for the hint
/// "Versions turn on once … is updated", and the forks made on two devices at the same time,
/// for "Continued on two devices".
pub const VERSIONS_SHOWN_MIGRATION: &str = "
CREATE TABLE sync_group_minor (
    device TEXT    PRIMARY KEY NOT NULL,
    minor  INTEGER NOT NULL
);
CREATE TABLE sync_message_fork (
    after  TEXT NOT NULL,
    device TEXT NOT NULL,
    chat   TEXT NOT NULL,
    PRIMARY KEY (after, device)
);
CREATE INDEX sync_message_fork_chat ON sync_message_fork (chat);
";
