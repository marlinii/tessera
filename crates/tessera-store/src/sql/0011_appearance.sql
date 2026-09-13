-- FACTS layer: appearance (spec §6 Pass 2 — aesthetic scoring, dominant
-- colors, screenshot/document classification).
--
-- Every analyzed photo gets exactly one `appearance` row, so the row doubles
-- as the pass's completion marker: no separate scan table is needed (unlike
-- OCR and tags, where "looked, found nothing" has to be recorded somewhere).
-- Bumping pass_version marks every row stale and re-runs the pass.

CREATE TABLE appearance (
    photo_id     INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    kind         TEXT    NOT NULL CHECK (kind IN ('photo', 'screenshot', 'document')),
    sharpness    REAL    NOT NULL,
    exposure     REAL    NOT NULL,
    colorfulness REAL    NOT NULL,
    aesthetic    REAL    NOT NULL,
    pass_version INTEGER NOT NULL,
    analyzed_at  INTEGER NOT NULL
);

-- Highlights read this index: best photographs first.
CREATE INDEX idx_appearance_best ON appearance (aesthetic DESC);

-- Dominant colors, one row per photo per vocabulary name. Names fold into
-- FTS on write, so "red" finds red photos with zero AI in the query path.
CREATE TABLE photo_color (
    photo_id INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    name     TEXT    NOT NULL,
    hex      TEXT    NOT NULL,
    fraction REAL    NOT NULL,
    PRIMARY KEY (photo_id, name)
) WITHOUT ROWID;

CREATE INDEX idx_photo_color_name ON photo_color (name);
