-- v19 — where a photo's place name came from.
--
-- Two things can name the place a photo was taken, and they are not equally
-- good in the same situations. The bundled reverse geocoder knows cities of
-- 15,000 and up and refuses to guess beyond 50 km, so on rural work it names
-- nothing at all. The capture app's burnt-in stamp names the town, the county
-- and the state — and it was written by a device that had the real thing.
--
-- A name with no provenance is a name the owner cannot weigh, so the source
-- travels with it.
ALTER TABLE location ADD COLUMN place_source TEXT;

-- Every name already stored came from the geocoder; nothing else could write
-- one until now.
UPDATE location SET place_source = 'geocoder' WHERE place_name IS NOT NULL;
