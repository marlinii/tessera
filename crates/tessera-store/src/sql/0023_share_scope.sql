-- v23 — a share holds a scope, not an album (spec §9.2): selections taken
-- in, selections left out, a name the peer sees instead of the scope, and
-- the album contributions land in.
--
-- `share` is rebuilt, because `album_id` can no longer be required. The
-- old table is renamed aside first, which carries `contribution`'s foreign
-- key with it; `contribution` is then rebuilt pointing at the new table,
-- and only then does the old one go — so no row ever points at nothing,
-- even for a moment. Ids are copied as they were, so every contribution and
-- audit line still names its share.
--
-- Should an album go, its shares no longer go with it (that would drop them
-- out from under their contributions). The selection is left naming an
-- album that holds nothing, and the landing goes with the album.
ALTER TABLE share RENAME TO share_old;

CREATE TABLE share (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    peer_id       INTEGER NOT NULL REFERENCES peer (id) ON DELETE CASCADE,
    name          TEXT    NOT NULL,
    scope         TEXT    NOT NULL,          -- JSON: {include: [..], exclude: [..]}
    landing_album INTEGER REFERENCES album (id) ON DELETE SET NULL,
    role          TEXT    NOT NULL,
    content       TEXT    NOT NULL,
    memory        TEXT    NOT NULL,
    created_at    INTEGER NOT NULL,
    revoked_at    INTEGER
);

INSERT INTO share
    (id, peer_id, name, scope, landing_album, role, content, memory, created_at, revoked_at)
SELECT s.id, s.peer_id, COALESCE(a.name, 'Shared album'),
       json_object('include', json_array(json_object('album', s.album_id)),
                   'exclude', json_array()),
       a.id, s.role, s.content, s.memory, s.created_at, s.revoked_at
  FROM share_old s LEFT JOIN album a ON a.id = s.album_id;

-- AUTOINCREMENT remembers the highest id ever handed out; carry it over so
-- a revoked share's id is never given to a new one.
UPDATE sqlite_sequence
   SET seq = max(seq, (SELECT seq FROM sqlite_sequence WHERE name = 'share_old'))
 WHERE name = 'share' AND EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'share_old');

CREATE TABLE contribution_new (
    photo_id    INTEGER PRIMARY KEY REFERENCES photo (id) ON DELETE CASCADE,
    peer_id     INTEGER NOT NULL REFERENCES peer (id),
    share_id    INTEGER NOT NULL REFERENCES share (id),
    received_at INTEGER NOT NULL
);
INSERT INTO contribution_new SELECT photo_id, peer_id, share_id, received_at FROM contribution;
DROP TABLE contribution;
ALTER TABLE contribution_new RENAME TO contribution;

DROP TABLE share_old;
CREATE INDEX idx_share_peer ON share (peer_id) WHERE revoked_at IS NULL;

-- The relay's bookkeeping is filed by collection — a scope's key — instead
-- of by album. An album's key is `+album={id}`, so what is already on the
-- relay stays where it is and is not sent again.
CREATE TABLE relay_collection_new (
    collection TEXT    PRIMARY KEY,
    queue      TEXT    NOT NULL UNIQUE,
    naming_key BLOB    NOT NULL,
    epoch      INTEGER NOT NULL
) WITHOUT ROWID;
INSERT INTO relay_collection_new
SELECT '+album=' || album_id, queue, naming_key, epoch FROM relay_collection;
DROP TABLE relay_collection;
ALTER TABLE relay_collection_new RENAME TO relay_collection;

CREATE TABLE relay_epoch_new (
    collection   TEXT    NOT NULL,
    epoch        INTEGER NOT NULL,
    preview_key  BLOB    NOT NULL,
    original_key BLOB    NOT NULL,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (collection, epoch)
) WITHOUT ROWID;
INSERT INTO relay_epoch_new
SELECT '+album=' || album_id, epoch, preview_key, original_key, created_at FROM relay_epoch;
DROP TABLE relay_epoch;
ALTER TABLE relay_epoch_new RENAME TO relay_epoch;

CREATE TABLE relay_holder_new (
    collection TEXT NOT NULL,
    endpoint   TEXT NOT NULL,
    content    TEXT NOT NULL,
    PRIMARY KEY (collection, endpoint)
) WITHOUT ROWID;
INSERT INTO relay_holder_new
SELECT '+album=' || album_id, endpoint, content FROM relay_holder;
DROP TABLE relay_holder;
ALTER TABLE relay_holder_new RENAME TO relay_holder;

CREATE TABLE relay_blob_new (
    collection TEXT    NOT NULL,
    name       TEXT    NOT NULL,
    epoch      INTEGER NOT NULL,
    digest     TEXT    NOT NULL,
    size       INTEGER NOT NULL,
    PRIMARY KEY (collection, name)
) WITHOUT ROWID;
INSERT INTO relay_blob_new
SELECT '+album=' || album_id, name, epoch, digest, size FROM relay_blob;
DROP TABLE relay_blob;
ALTER TABLE relay_blob_new RENAME TO relay_blob;

-- What the scope rules look up by.
CREATE INDEX IF NOT EXISTS idx_location_place ON location (place_name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_location_area  ON location (admin_area COLLATE NOCASE);
