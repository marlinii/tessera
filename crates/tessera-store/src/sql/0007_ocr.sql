-- FACTS layer: OCR (spec §6 Pass 2, §7.1 ocr_text).
--
-- `ocr_text` holds the recognized regions; `ocr_scan` records that a photo
-- was scanned at all (a scan that finds nothing still completes — that marker
-- is what keeps the pass incremental), versioned so a stronger model can
-- mark the library stale and re-run with no re-ingest.

CREATE TABLE ocr_text (
    photo_id   INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    seq        INTEGER NOT NULL,
    text       TEXT    NOT NULL,
    bbox       TEXT,
    confidence REAL    NOT NULL DEFAULT 0,
    PRIMARY KEY (photo_id, seq)
) WITHOUT ROWID;

CREATE TABLE ocr_scan (
    photo_id     INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    pass_version INTEGER NOT NULL,
    scanned_at   INTEGER NOT NULL
);
