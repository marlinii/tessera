-- How this library was processed (spec §5.1).
--
-- Small on purpose: facts about the library itself, not about any photo. The
-- first of them is the decoder build that produced the pixel-derived layers,
-- which is what lets an upgrade know those layers need redoing.

CREATE TABLE library_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;
