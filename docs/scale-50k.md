# 50,000-photo scale test

The Phase 1 milestone is "import a 50k-photo folder… UI browsing smoothly",
but no library larger than 831 photos had been tested. This report covers
the first run at that size, on a 12-core desktop with an NVMe disk.

The test library was built from a real field library (2,949 photos, two
cameras, five file-naming schemes) so that the workload resembles real use:
50,000 photos in day-named folders over three years, 15,000 byte-identical
duplicates in a "Backup copy" tree, bursts of two to four frames a few
seconds apart, and 12 unreadable files. Two deliberate compromises: photos
were re-encoded at a smaller size so 50,000 fit on the disk (a quarter remain
at the cameras' full 12 megapixels, which keeps decode cost realistic), and
pixels repeat across copies, so the test does not measure perceptual
near-duplicate detection.

## Results

| | At 50,007 photos |
|---|---|
| Import, before fixes | 4 h 01 m (3.5 photos/s) |
| Import, after fixes | **49 m** (17 photos/s end to end; 31/s with nothing else running) |
| Database | 451 MB |
| Thumbnail cache | 1.6 GB |
| Daemon memory | 1.06 GB at start, 1.35 GB at 50k, 1.70 GB peak |
| Duplicates skipped | 15,000 of 15,000 |
| Unreadable files, kept and recorded | 7 |

Enrichment dominates. With four local models enabled, enrichment ran at about
160 photos per minute, so a library of this size takes roughly two days to
enrich fully. The work resumes after restarts, and the interface shows which
pass is running and its progress.

## Issues found and fixed

**The grid rendered every tile it had loaded.** At 4,112 photos that was 9,276
DOM nodes, growing linearly (about 113,000 at 50,000), all laid out on every
frame while about twenty were visible. Rows now store their offset and only
visible rows are rendered: **650 nodes, constant**, with heap size and layout
time also constant, measured over 30 pages at both 16,729 and 50,007 photos.

**A timeline page took 509 ms.** Collapsing bursts queries, per page, the
frames in each burst and its best frame, and `live_photo_pair_id` had no
index, so each query scanned all 50,000 rows. With a partial index a page
takes **3 ms** (170 times faster), and the first page went from 267 ms to
2 ms.

**Listing entities took 1,339 ms.** Each entity's visible photos were counted
by fetching its photos and then each photo, one query per photo per entity.
A single grouped query takes **110 ms** and holds up at 30,000 entities.

**Import used one of twelve cores.** Decoding accounts for nearly all of the
179 ms per photo. The job queue already claimed jobs atomically, so workers
now share it: **5.6 to 31.0 photos/s**. Two race conditions only appear with
parallel workers (two workers processing the same bytes, and two writing the
same thumbnail), and both are now covered by tests. Thumbnails are written to
a temporary name and renamed into place, which also prevents a power failure
from leaving a partial thumbnail in the cache.

**Progress reporting took 581 ms.** Six passes each scanned the photo table
to report their remaining work, and the scheduler asked twice per batch.
Passes now report what they claimed, and the totals shown in the interface
are computed at most once every three seconds. The scheduler's share of this
cost turned out to be about 1%, not the predicted 30%, because model
inference dominates each slice.

**The sidebar listed every event.** There were 317 by the time this was
noticed, and the number grows with use. Lists now show eight items, with the
rest one click away.

## What scaled without changes

- Deduplication: all 15,000 hard-linked copies were recognized as existing
  photos.
- Keyset pagination: unchanged at 50,000.
- Search: 7 ms for keyword search and 82 ms for semantic search across 50,000
  embeddings. Semantic search is still a linear scan; it is within the spec's
  "sub-second" target but is the next number to watch.
- Photo details and thumbnail serving: about 1 ms.
- Memory: grew by 300 MB over 50,000 imports, then leveled off.

## Findings from the larger source library

The source library grew from 831 to 2,949 real photos for this run, and the
new photos included cases the earlier set did not:

- **A second photographer** using an Apple camera alongside the Samsung, in
  separate folders, with day names in four formats and a typo
  (`Ean 07_15_26 photos`). Both capture apps print an overlay, so asset
  identification works for both: 65% of photos across all naming schemes.
- **Before and after pairs** named `NJUNS-7005116_Pre.jpg` and `_Post.jpg`.
  Nothing in the pixels links them, and the printed index numbers differed
  or were missing, so the library placed them on two different poles or on
  none. Of 14 complete pairs, **none were grouped together**. File names are
  now parsed, with camera counters ignored, and **all 14** pairs are grouped.
- **A third of the tree was duplicated**: 1,051 redundant files, including a
  complete nested copy of the original library. All were deduplicated.
- **A HEIC file**, which is imported, listed under "could not be read" with
  the reason, and will be processed once a HEIC decoder is added.

## Next steps

- **Semantic search is a linear scan** over all embeddings: 82 ms at 50,000,
  so roughly one second at 500,000. A vector index will be needed, but not
  until measurements call for it.
- **Burst grouping scans the whole library** whenever a fast pass does work.
  It was not the bottleneck at 50,000 (the models are), but it is the one
  part of the scheduler whose cost still grows with library size.
- **Enrichment takes two days** for 50,000 photos with four local models. It
  is worth measuring how much of that is decoding that the thumbnail cache
  could serve instead.
