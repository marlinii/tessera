-- The owner's phones (spec §5.3): paired once, known by their key after.
CREATE TABLE phone (
    id          INTEGER PRIMARY KEY,
    endpoint    TEXT    NOT NULL UNIQUE,  -- its iroh key, hex
    name        TEXT    NOT NULL,
    model       TEXT    NOT NULL DEFAULT '',
    folder      TEXT    NOT NULL UNIQUE,  -- under the library's phones/
    paired_at   INTEGER NOT NULL,
    last_seen   INTEGER,
    photos      INTEGER NOT NULL DEFAULT 0,
    bytes       INTEGER NOT NULL DEFAULT 0
);

-- What phones have sent, by content: kept after the photo is deleted, and
-- after the phone is unpaired, so the same photo is not sent again.
CREATE TABLE phone_sent (
    content_hash BLOB    NOT NULL PRIMARY KEY,
    phone_id     INTEGER REFERENCES phone (id) ON DELETE SET NULL,
    sent_at      INTEGER NOT NULL
);
