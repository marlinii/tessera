-- v26 — shared spaces (spec §9.4): one of the owner's albums that several
-- peers look at and add to, each through a share of their own.
--
-- The album is the space's photos and its name; the dials are the space's,
-- copied onto each member's share when it is granted. A closed space is
-- kept, like a revoked share, so its members' old shares still say what
-- they were part of.
CREATE TABLE space (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    album_id   INTEGER NOT NULL REFERENCES album (id),
    content    TEXT    NOT NULL,
    memory     TEXT    NOT NULL,
    agents     INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    closed_at  INTEGER
);
-- One open space per album: two would be one gallery with two member lists.
CREATE UNIQUE INDEX idx_space_album ON space (album_id) WHERE closed_at IS NULL;

ALTER TABLE share ADD COLUMN space_id INTEGER REFERENCES space (id);
CREATE INDEX idx_share_space ON share (space_id) WHERE space_id IS NOT NULL;
