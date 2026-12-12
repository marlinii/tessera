# Exports and receipts

The library signs two kinds of records (master spec §13.2, §14.1): receipts
and exports. Both are signed with the hub's Ed25519 key, the same key peers
identify the library by, and neither makes a network connection.

## Receipts

The library signs a receipt for every photo, stating that a file with a
given content hash was imported at a given time. Receipts are created in the
background shortly after import (`passes::receipts`, the first step of every
enrichment slice) and stored in the `receipt` table with the content hash,
time, hub key and signature. Each photo has one receipt, and the first one
is kept.

The signed message has three lines:

```
tessera/receipt/1
<BLAKE3 of the file, hex>
<import time, unix milliseconds>
```

The time is when the library recorded the import. Photos imported before
receipts existed use their recorded import time and are signed later.

A receipt is the library's own statement based on its own clock, so on its
own it proves nothing to a third party. It provides two things:

- **Integrity checks.** A photo's detail panel checks the receipt against
  the file on disk and reports when the file has changed or is missing
  (`GET /api/photos/:id/receipt` returns `signed`, `by_this_hub` and
  `file: same|changed|missing`). The receipt is kept in either case.
- **One hash for all receipts.** `GET /api/receipts` returns the Merkle root
  of all receipts (BLAKE3, ordered by time, then hash). Recording this value
  somewhere with a trusted date, such as an email or a public timestamping
  service, fixes every receipt in time without revealing anything about the
  photos. Tessera displays the root but never sends it anywhere.

Photos in vaults get receipts like any other photo. Their receipts are shown
only while the vault is unlocked and are never exported.

## Exports

An export is a folder of plain files describing what the library knows, in
formats other tools can read. `POST /api/exports` writes one into `exports/`
beside the library, named by its creation time. The daemon does not accept a
destination and never sends an export anywhere; it leaves the computer only
when the owner copies it.

| File | Contents |
|---|---|
| `captions.jsonl` | One photo per line with its description, date, place name and tags, for fine-tuning a vision model |
| `graph.jsonld` | Places, objects, events, months and years with their photos (JSON-LD, schema.org terms), for retrieval and other tools |
| `questions.jsonl` | Questions and answers, for fine-tuning a small model on this library |
| `corrections.jsonl` | Place names and event titles corrected by the owner, for retraining |
| `receipts.jsonl` | The receipt of every photo in the export |
| `images/` | Originals of the described photos, if requested, each named by its content hash |
| `manifest.json` | Contents of the export: size, record count and BLAKE3 hash of each file, the hub key and the allowed use |
| `manifest.sig` | The hub's signature over the exact bytes of `manifest.json` |

### What is never exported

These rules are defined in one place, `tessera-export/src/export.rs`:

- **Nothing in a vault, locked or unlocked.** Unlocking a vault shows it on
  the owner's screen; it does not make it exportable.
- **Sensitive photos only when the owner selects them.** While any
  sensitive photo is excluded, summaries that cover it (of an event, month
  or place) are excluded too, since a summary contains part of the photo's
  information. The event itself is kept, with the photos that can be
  exported.
- **No face data.** No people, names or corrections about either (Design
  Law 7). Only corrections to place names and event titles are exported, and
  only for places and events included in the export.
- **No paths or coordinates.** Photos are identified by content hash and
  places by name. Folder names and exact positions are not exported.
- **No placeholder captions.** The mock captioner only names a color, and
  training on its output would teach that. Only captions from a real model
  are written, so `captions.jsonl` is empty in a build without one. A
  dataset with no records is not written at all, and the screen says which
  datasets were skipped and why.
- **No altered images.** An original is copied only if the file on disk
  still matches the hash recorded at import. Otherwise its record is written
  without the image, and the owner is told how many were skipped.

Every answer in `questions.jsonl` is a summary or description the library
already holds. Nothing is generated for the export.

Exported originals are copied unchanged and therefore carry no C2PA
manifest. Images the library creates (edits and Studio output) carry a
signed C2PA manifest from the moment they are saved; see
[`studio.md`](studio.md).

### Signature and allowed use

The manifest lists each file by hash, and the hub signs the manifest, so one
signature covers every byte. `GET /api/exports/:name` (and
`tessera_export::verify`) checks that the signature belongs to the named
hub, that every file matches the manifest, that no files were added, that
every image matches the hash in its name, and that every receipt is signed.
Any change to a caption, to the manifest, or an added file is detected.

Verification shows that an export is what its hub signed. Whether that hub
is trusted is a separate question; the screen shows "signed by another
library" when the key is not this library's.

The owner chooses an allowed use: personal use only, family use, viewing
only, or use but not for model training. It is recorded in the manifest, so
it is covered by the signature and cannot be removed without invalidating
the export (spec §14.1, "consent-wrapped"). It is a declaration, not an
enforcement mechanism.

### Exports are not encrypted

The library is encrypted at rest, but an export is plain files readable by
anyone with the folder. It is written with owner-only permissions (`0700`
for the folder, `0600` for files), and the screen says so before an export
is created.

## Not built

- **Anchoring the Merkle root** with a public timestamping service. This
  would send one hash off the computer, and the owner should choose the
  service.
- **Inclusion proofs** that show one receipt is covered by a root without
  revealing the others.
- **Exporting to a chosen folder.** The owner copies the export where it is
  needed.
