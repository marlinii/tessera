-- The timeline's index: newest first over "when it happened", which is the
-- capture time when there is one and the import time when there is not.
--
-- Partial (active rows only) and on the same expression the query orders by,
-- so a page is a range scan of `limit` rows rather than a sort of the library.

CREATE INDEX idx_photo_timeline
    ON photo (COALESCE(taken_at, imported_at) DESC, id DESC)
    WHERE status = 'active';
