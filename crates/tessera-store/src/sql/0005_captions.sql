-- Migration 0005 — VLM captions (spec §6 Pass 3, §7.1 `caption`)
-- One caption per (photo, model). `pass_version` marks the caption-pass revision
-- that produced the text, so a stronger model or prompt can re-run the pass
-- (photos with an older pass_version count as "needing caption") without
-- re-ingesting anything. Caption text is folded into `photo_fts` on write.

CREATE TABLE caption (
    photo_id     INTEGER NOT NULL REFERENCES photo (id) ON DELETE CASCADE,
    model        TEXT    NOT NULL,
    pass_version INTEGER NOT NULL,
    text         TEXT    NOT NULL,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (photo_id, model)
) WITHOUT ROWID;

CREATE INDEX idx_caption_model ON caption (model);
