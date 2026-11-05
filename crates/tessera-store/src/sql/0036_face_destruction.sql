-- The record of face data destroyed (BIPA §15(a)-style retention: proof that
-- the schedule is kept). Dates and counts only — never a name, a template, a
-- photo or a person's key — so it is kept when faces are turned off: it is
-- what shows they were.
CREATE TABLE face_destruction (
    id        INTEGER PRIMARY KEY,
    at        INTEGER NOT NULL,
    -- 'schedule' (people never named, past the retention period),
    -- 'person' (the owner forgot someone), 'faces_off' (everything).
    reason    TEXT    NOT NULL,
    templates INTEGER NOT NULL,
    people    INTEGER NOT NULL DEFAULT 0
);
