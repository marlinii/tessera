-- Watched folders (spec §5.1): the places the owner pointed Tessera at.
--
-- The path is the identity: watching a folder twice is watching it once.

CREATE TABLE source_folder (
    path            TEXT PRIMARY KEY,
    added_at        INTEGER NOT NULL,
    last_scanned_at INTEGER
) WITHOUT ROWID;
