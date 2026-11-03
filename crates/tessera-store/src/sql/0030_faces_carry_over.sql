-- People carried across a re-detection (spec §6 Pass 2, Design Law 7, 10).
--
-- A new detector, or a decoder that reads the photos differently, finds
-- every face again. What the owner did — the people they named, the faces
-- they confirmed or took out of someone — is carried onto the faces found
-- at the same place in the same photo. Boxes are compared as fractions of
-- the frame the detector looked at, so a decoder that reads a file at
-- another size still matches; this is that frame, per scan.
--
-- Nullable: scans before this were never told, and their boxes are then
-- compared as they are.

ALTER TABLE face_scan ADD COLUMN frame_w INTEGER;
ALTER TABLE face_scan ADD COLUMN frame_h INTEGER;
