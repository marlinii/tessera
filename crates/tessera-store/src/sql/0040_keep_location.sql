-- Whether a share's originals keep where they were taken. Off unless the
-- owner says: an original sent to a peer has its GPS removed
-- (tessera_index::location). A space's members follow the space.
ALTER TABLE share ADD COLUMN keep_location INTEGER NOT NULL DEFAULT 0;
ALTER TABLE space ADD COLUMN keep_location INTEGER NOT NULL DEFAULT 0;
