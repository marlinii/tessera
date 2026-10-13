-- v22 — sharing through a relay while one side is offline (spec §9.3).
--
-- Owner-side bookkeeping only. What sits on the relay is sealed; this is
-- how the owner's hub knows what it sealed, under which keys, and for whom.
--
-- Deliberately no foreign keys to album, share or peer. When an album is
-- deleted or a peer unpaired, the rows that point at the relay must outlive
-- it, or the next publish would not know what to take down or whom to shut
-- out — and a stale manifest would sit on the relay for its peer to read.
CREATE TABLE relay_collection (
    album_id   INTEGER PRIMARY KEY,
    queue      TEXT    NOT NULL UNIQUE,
    naming_key BLOB    NOT NULL,
    epoch      INTEGER NOT NULL
);

CREATE TABLE relay_epoch (
    album_id     INTEGER NOT NULL,
    epoch        INTEGER NOT NULL,
    preview_key  BLOB    NOT NULL,
    original_key BLOB    NOT NULL,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (album_id, epoch)
) WITHOUT ROWID;

-- Who holds an album's current keys, by hub key.
CREATE TABLE relay_holder (
    album_id INTEGER NOT NULL,
    endpoint TEXT    NOT NULL,
    content  TEXT    NOT NULL,
    PRIMARY KEY (album_id, endpoint)
) WITHOUT ROWID;

-- Photos already on the relay, by their keyed name there.
CREATE TABLE relay_blob (
    album_id INTEGER NOT NULL,
    name     TEXT    NOT NULL,
    epoch    INTEGER NOT NULL,
    digest   TEXT    NOT NULL,
    size     INTEGER NOT NULL,
    PRIMARY KEY (album_id, name)
) WITHOUT ROWID;

-- Each share's manifest as last left on the relay.
CREATE TABLE relay_manifest (
    share_id     INTEGER PRIMARY KEY,
    endpoint     TEXT    NOT NULL,
    digest       TEXT    NOT NULL,
    published_at INTEGER NOT NULL
);

-- The relay a peer said it leaves things on while it is offline.
ALTER TABLE peer ADD COLUMN relay_hint TEXT;
