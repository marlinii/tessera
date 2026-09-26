-- v21 — sharing between hubs (spec §9.2–§9.3).
--
-- Pairing pins a public key; nothing else identifies a peer. An invite is a
-- one-time secret carried out of band, kept here only as its hash, so a copy
-- of this database cannot be used to pair.
CREATE TABLE share_invite (
    secret_hash TEXT    PRIMARY KEY,
    expires_at  INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE peer (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    endpoint   TEXT    NOT NULL UNIQUE,
    name       TEXT    NOT NULL,
    addr_hint  TEXT,
    paired_at  INTEGER NOT NULL
);

-- One album granted to one peer, with the three dials of §9.2. A revoked
-- share is kept, not deleted: the audit log points at it, and "what did I
-- once give this person" is the owner's question to be able to answer.
--
-- AUTOINCREMENT on both: an id handed out again would let an old grant or
-- an old audit line be read as belonging to something new.
CREATE TABLE share (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    album_id   INTEGER NOT NULL REFERENCES album (id) ON DELETE CASCADE,
    peer_id    INTEGER NOT NULL REFERENCES peer (id) ON DELETE CASCADE,
    role       TEXT    NOT NULL,
    content    TEXT    NOT NULL,
    memory     TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
);
CREATE INDEX idx_share_peer ON share (peer_id) WHERE revoked_at IS NULL;

-- Where a photo came from, when it came from a peer.
CREATE TABLE contribution (
    photo_id INTEGER PRIMARY KEY REFERENCES photo (id) ON DELETE CASCADE,
    peer_id  INTEGER NOT NULL REFERENCES peer (id),
    share_id INTEGER NOT NULL REFERENCES share (id),
    received_at INTEGER NOT NULL
);

-- Every request a peer made, answered or not. Strangers too: the key that
-- knocked is recorded even when it belongs to no one the owner paired with.
CREATE TABLE peer_audit (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    peer_id    INTEGER REFERENCES peer (id) ON DELETE SET NULL,
    endpoint   TEXT    NOT NULL,
    request    TEXT    NOT NULL,
    share_id   INTEGER,
    allowed    INTEGER NOT NULL CHECK (allowed IN (0, 1)),
    detail     TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX idx_peer_audit_peer ON peer_audit (peer_id, id);
