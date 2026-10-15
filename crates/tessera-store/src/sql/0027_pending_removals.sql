-- Photos this library asked to have taken out of another hub's space while
-- that hub was offline (§9.4). The request itself waits, sealed, in the
-- owner's relay inbox; this is the asker's own note of it, so it can say
-- "coming out" until the owner has decided, and what the owner said if no.
CREATE TABLE pending_removal (
    peer_id   INTEGER NOT NULL REFERENCES peer(id) ON DELETE CASCADE,
    share     INTEGER NOT NULL,   -- the share's id on the owner's hub
    photo     TEXT    NOT NULL,   -- content hash, hex
    asked_at  INTEGER NOT NULL,
    refused   TEXT,               -- the owner's words, when it said no
    PRIMARY KEY (peer_id, share, photo)
);
