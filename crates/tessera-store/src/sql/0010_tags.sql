-- FACTS layer: tags (spec §6 Pass 2, §7.1 tag).
--
-- One table, two sources: `ai` rows are replaced wholesale per photo when
-- the object pass re-runs; `user` rows are the owner's words and no pass
-- ever touches them. `object_scan` is the per-photo completion marker that
-- keeps the pass incremental and re-runnable by pass_version.

CREATE TABLE tag (
    photo_id     INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    tag          TEXT    NOT NULL,
    source       TEXT    NOT NULL CHECK (source IN ('user', 'ai')),
    confidence   REAL    NOT NULL DEFAULT 1,
    pass_version INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (photo_id, tag, source)
) WITHOUT ROWID;

CREATE INDEX idx_tag_tag ON tag (tag);

CREATE TABLE object_scan (
    photo_id     INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    pass_version INTEGER NOT NULL,
    scanned_at   INTEGER NOT NULL
);
