-- Bursts, looked up by the group they belong to (spec §6 Pass 1).
--
-- Every timeline page asks which frames each burst on it contains, and which
-- of them is the keeper. Without this, each of those questions reads every
-- photo in the library: measured at 50,000 photos, a single page of the
-- timeline took 509 ms, nearly all of it scanning.
--
-- Partial, because most photos are not part of a burst and an index over
-- their NULLs would be a copy of the table for nothing.
CREATE INDEX idx_photo_group ON photo (live_photo_pair_id)
    WHERE live_photo_pair_id IS NOT NULL;
