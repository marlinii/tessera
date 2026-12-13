-- Files the library holds but could not read.
--
-- The decoder version is the point of the table: a file recorded here is not
-- retried by this build, and every record becomes stale the moment the
-- decoder learns something new — which is what lets a future HEIC or RAW
-- decoder pick up everything it previously could not, with no re-import.

CREATE TABLE decode_failure (
    photo_id        INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    decoder_version INTEGER NOT NULL,
    reason          TEXT    NOT NULL,
    failed_at       INTEGER NOT NULL
);
