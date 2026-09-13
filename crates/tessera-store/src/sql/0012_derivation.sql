-- Provenance: an image made from another image (spec §8.3 commit_edit).
--
-- Tessera never edits an original in place, so every edit adds a row here
-- pointing back at the frame it came from. One row per derived photo; the
-- index the other way answers "what has been made from this one".

CREATE TABLE derivation (
    photo_id   INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    source_id  INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    ops_json   TEXT    NOT NULL,
    created_by TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_derivation_source ON derivation (source_id);
