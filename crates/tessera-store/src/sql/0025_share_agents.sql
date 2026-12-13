-- Whether a share's peer may let its agents search it. Off for
-- every share already granted: the owner agreed to people looking, not to
-- their agents asking.
ALTER TABLE share ADD COLUMN agents INTEGER NOT NULL DEFAULT 0;
