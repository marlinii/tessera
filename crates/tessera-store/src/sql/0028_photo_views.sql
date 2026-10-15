-- When the owner opened each photo in Tessera (§10.4). "Forgotten" means
-- never opened here: a photo with no row has not been looked at since the
-- library began keeping track. Kept on this machine only, like everything.
CREATE TABLE photo_view (
    photo_id         INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    first_viewed_at  INTEGER NOT NULL,
    last_viewed_at   INTEGER NOT NULL,
    views            INTEGER NOT NULL
);
