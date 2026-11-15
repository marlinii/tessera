# Exports and receipts

Two things the library puts its name to (master spec §13.2, §14.1). Both are
signed with the hub's key — the same Ed25519 key peers know the library by —
and neither opens a socket.

## Receipts

For every photo, the library signs a receipt: *a file with this content was
taken in at this time*. It is made in the background within moments of an
import (`passes::receipts`, first in every enrichment slice) and is kept in the
`receipt` table: content hash, time, hub key, signature. A photo has one, and
the first stands.

What is signed is three lines:

```
tessera/receipt/1
<BLAKE3 of the file, hex>
<time taken in, unix milliseconds>
```

The time is when the library recorded taking the file in. For photos imported
before receipts existed, that is the import time on record, signed later.

A receipt is the library's own word on its own clock. It proves nothing to a
stranger by itself. What it gives:

- **The file is still the file.** A photo's detail panel checks the receipt
  against the file on disk, and says when the file has changed or gone
  (`GET /api/photos/:id/receipt` → `signed`, `by_this_hub`, `file:
  same|changed|missing`). The receipt stays either way.
- **One number for all of them.** `GET /api/receipts` gives the Merkle root of
  every receipt (BLAKE3; receipts ordered by time, then hash). Written down
  anywhere dated — a notebook, an email to yourself, a public timestamping
  service — it fixes every receipt in time, and says nothing about any photo.
  Tessera shows the number; it does not send it anywhere.

A photo in a vault is receipted like any other. Its receipt is shown only
while the vault is open, and never leaves in an export.

## Exports

An export is a folder of plain files — what the library knows, in forms other
tools read. `POST /api/exports` writes one into `exports/` beside the library,
named by the time it was made. The daemon takes no destination and sends an
export nowhere: it leaves the machine when the owner moves it.

| file | what it is |
|---|---|
| `captions.jsonl` | a photo and its description, one a line, with when, where (by name) and its tags — for tuning a vision model |
| `graph.jsonld` | places, things, events, months and years, and the photos each holds (JSON-LD, schema.org terms) — for retrieval and other tools |
| `questions.jsonl` | questions and answers — for tuning a small model to know this library |
| `corrections.jsonl` | place names and event titles the owner put right — for retraining |
| `receipts.jsonl` | the receipt of every photo in the export |
| `images/` | the originals of the described photos, when asked for, each named by its content hash |
| `manifest.json` | what is in the export: each file's size, record count and BLAKE3; the hub's key; the allowed use |
| `manifest.sig` | the hub's signature over `manifest.json`, byte for byte |

### What stays home

These are decided in one place, `tessera-export/src/export.rs`, and nowhere
else:

- **Nothing in a vault is exported — open or closed.** Unlocking a vault shows
  it on the owner's screen; it does not put it in a file.
- **A sensitive photo is exported only when the owner ticks it in.** While any
  is held back, a summary that was written over it — an event's, a month's, a
  place's — is held back too. A digest of a photo is the photo, in part. The
  event itself stays, with the photos that may go.
- **Nothing of the face layer.** No person, no name, no correction about
  either (Design Law 7). Only corrections of place names and event titles are
  exported, and only for places and events that are themselves in the export.
- **No paths and no coordinates.** A photo is named by its content hash; a
  place by its name. Folder names and exact positions stay.
- **No stand-in descriptions.** A caption made by the mock captioner names a
  colour; training on it would teach that. Only a real model's caption is
  written, so `captions.jsonl` is empty in a build without one — and a dataset with nothing in it is not written at all: the screen says which, and why.
- **No picture that is not the picture.** An original is copied only if the
  file on disk still hashes to what was imported; otherwise the line goes
  without its image and the owner is told how many.

Every answer in `questions.jsonl` is a summary or a description the library
already holds. Nothing is composed for the export.

### The signature, and the allowed use

The manifest names each file by hash, and the hub signs the manifest, so one
signature covers every byte. `GET /api/exports/:name` (and
`tessera_export::verify`) checks all of it: the signature is the named hub's,
each file is the one listed, nothing was added, each picture is the content
its name says, each receipt is signed. Any change — to a caption, to the
manifest, a file slipped in — shows.

Verification says an export is what *its* hub signed. Whether that hub is one
you trust is a separate question; the screen says "signed by another library"
when the key is not this one's.

The owner picks an allowed use — for me alone, for my family's own use, may be
looked at and nothing more, may be used but not to train a model. It is a line
in the manifest, so it is under the signature and cannot be dropped from an
export without breaking it (spec §14.1, "consent-wrapped"). It is a statement,
not an enforcement: a file cannot stop anyone doing anything.

### An export is not encrypted

The library is encrypted where it lies. An export is plain files, readable by
anyone who gets the folder: it is written owner-only (`0700`, files `0600`),
and the screen says so before one is made.

## Not built

- **C2PA manifests** on exported and edited pictures (spec §14.1). Receipts
  and the signed manifest are the library's own format; C2PA is what other
  software reads, and comes with Studio, whose outputs must carry it.
- **Anchoring the root** to a public timestamping service. One hash would
  leave the machine; the owner should choose where to, and nothing here picks
  a service for them.
- **Inclusion proofs** — showing one receipt is under a root without the
  others.
- **Exporting to a chosen folder.** The owner moves it.
