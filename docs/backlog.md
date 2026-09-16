# Backlog — what real use has shown is missing

Everything here was found by running Tessera against a real library (831
utility-pole photos from a Samsung phone) and, for the first time, **looking at
the interface** in a browser. Nothing here is speculative; each item names what
was observed.

Ordered by how much it costs the owner, not by how hard it is.

## Interface

### 1. The grid crops every portrait photo
`.tile { aspect-ratio: 1 }` with `object-fit: cover` puts phone photos — which
are portrait — into square tiles, showing the middle third and hiding the rest.
On the field library that hides the burnt-in overlay carrying the index number
and the address, which is most of what makes those photos identifiable at a
glance.

Fix: let tiles take the photo's aspect ratio (a masonry or fixed-row-height
grid), or default to a portrait tile with a density toggle.

### 2. Bursts are detected and never used
The library groups bursts and picks the sharpest frame (`best_in_group`), and
the grid shows a "burst" badge — but every frame still takes a tile. A day of
field work with five shots of one pole looks like five photos.

Fix: collapse a burst to its keeper in the timeline, with "4 more like this" to
expand.

### 3. Identified assets are invisible
460 poles are entities in the brain, addressable by agents through
`find_entity` / `get_entity`. The GUI has no Assets section, no asset view, and
no way to search them. The owner cannot see the thing the library worked
hardest to learn.

Fix: a sidebar section listing assets by photo count, an asset view, and the
REST endpoints to back them (the MCP tools exist; the HTTP API does not).

### 4. No routing
View state lives in React state only. A deep link always lands on the timeline,
the back button does nothing, and no view can be linked to or shared — not an
album, not an event, not a person, not an asset. It also blocks screenshot
testing of anything but the first screen.

Fix: URL-backed views (`/album/3`, `/event/12`, `/asset/87`), which the server
already supports — unknown paths serve the app.

### 5. Nothing shows what could not be read
The header reports a count of unreadable files, but there is no way to see
*which* files or *why*. `DecodeStore::unreadable()` returns exactly that list,
with a reason per file, and no endpoint exposes it.

Fix: an endpoint plus a small view — "12 files could not be read", with names
and reasons, so a format gap is visible rather than a mystery.

### 6. Enrichment progress is a single number
"N to enrich" does not say what is happening or how fast. A local VLM takes
minutes per photo, so a library can legitimately be enriching for days; the
owner should be able to see which pass is running and how far along it is.

### 7. Smaller things
- Colour swatches are unlabelled and give no hint that clicking searches.
- Watched folders show only the last path segment; two folders named `photos`
  are indistinguishable.
- The photo detail modal has never been seen rendered — it needs one pass in a
  real browser.

## Features

### 8. Corrections cannot reach assets
A misread index number (a 213 read as a 273) attaches a photo to the wrong
pole, and the owner has no way to say so. The corrections loop covers place
renames, event titles and person names; asset labels and membership are not
correctable — which is exactly the case where recognition is fallible.

### 9. OCR reads the overlay on about half the photos
Measured: an identifier was read on 462 of 831, correct 94% of the time where
read. Investigated and ruled out as a pipeline problem — the text region is
detected and mis-recognised, and downscaling, cropping to the overlay, and 2×
upscaling all made recognition worse rather than better. Improving this means a
better recogniser, not a different pipeline.

### 10. The appearance pass still decodes full-resolution frames
Embedding and tagging read the cached thumbnail (a 50× saving, measured); the
appearance pass still decodes the original for every photo, though it works at
128² and 512² internally and Pass-1 quality already measured sharpness and
exposure from the original at ingest.

### 11. Known gaps carried forward
- **HEIC** — cannot be built or verified here (no libheif headers, no encoder
  for fixtures). A HEIC imports honestly today and will be picked up
  automatically when a decoder lands.
- **Faces** — the detector is still a mock. Needed before Phase 4 sharing, per
  the spec, and not before.
- **Live Photos** — pairing a still with its motion clip needs video ingest.
