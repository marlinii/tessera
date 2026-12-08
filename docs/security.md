# Security at rest

The owner's rule (2026-11-04): "Securing and protecting local-only facial
recognition data is extremely important, but I want all data in this software
just as secure and protected." Faces had the most care; this brings everything
the library holds up to it.

## The library key

Everything Tessera knows — captions, text read from photos, places, names,
albums, corrections, shares and their keys, what agents asked, the hub's own
identity — is in one SQLite database, encrypted whole by **SQLCipher**
(AES-256, every page authenticated, the write-ahead log too). Thumbnails are
sealed under the same key (XChaCha20-Poly1305, `tessera_core::sealed`) and
named by a keyed hash, so a copy of the folder shows neither the pictures nor
which photos the library holds.

The key is 256 random bits, and **is** the owner's 24 recovery words (BIP 39
English; the last word carries a checksum, so a mistyped word is caught). The
database key and the file key are derived from it (`blake3::derive_key`, one
context each). It never changes, so:

- the words open **every backup ever made**, from any day;
- on another computer, or here when the keychain has lost it, the library
  starts **locked** and opens with the words (`unlock.rs`), and the keychain
  keeps the key from then on;
- the keychain — Keychain, Credential Manager, the Secret Service — only saves
  typing them. A computer without one names a key file:
  `TESSERA_LIBRARY_KEY_FILE`.

Which key the keychain holds for a library is named by a random id in
`<database>.keyid`, which travels with the folder and says nothing.

## Photos the library keeps itself

Some photos have no home but the library's folder: sent by peers
(`received/`), collected from their shares to look at offline (`mirror/`),
cut from screenshots (`rescued/`), drafted and committed in the workshop and
Studio (`tessera-edits/`), sent by the owner's phones (`phones/`, see
[phones](phones.md)). In an encrypted library each of those folders is
sealed (`tessera_core::sealed`, `tessera_server::held`): every file written
there — photos, drafts and their notes, a peer's share and what was
collected of it — is encrypted under the file key, written whole, readable
by the owner's account only, and a photo is named by a keyed hash, so the
folder shows neither pictures nor what they are or who sent them. Every
reader of a photo — decoding, hashing, serving it, sharing it, exporting
it — opens what is sealed and reads the owner's own photos as they are.

Files from before are sealed at the next start, before anything reads
them: a photo is moved to a sealed copy under a keyed name and its record
pointed there, and only then is the plain file overwritten and removed;
anything else is sealed where it lies, the sealed copy in place before the
plain bytes are overwritten.

**Never locked out by a key nobody saw.** When the keychain cannot keep the
key, the library stays unencrypted — and says so on every screen — rather than
being encrypted under a key only memory holds. It is encrypted at the first
start where the keychain works. Until the owner types three of the words back
(Security, in the app), every screen asks them to write the words down.

**A library from before** is encrypted the first time it opens: exported into
an encrypted copy, the copy checked table by table (every row count, the
full-text index's own tables included) and then opened through a connection of
its own, and only then the original overwritten and removed. An export cut
short is thrown away and done again; a checked copy found at start is put in
place. Thumbnails made before are sealed in the background and the old files
overwritten. The hub key moves from `hub.key` into the database, so peers know
a restored library as the one they paired with.

## The face key, inside it

Face templates stay sealed again under the face key, which has no words and
lives only in the keychain: turning faces off destroys it first, so even a
backup opened with the recovery words gives up no template made before. A
library restored elsewhere finds faces again; names and choices are kept.

## Deleting

`PRAGMA secure_delete` is on for every connection: whatever is deleted is
overwritten in the database, not merely unlinked. Every five minutes the daemon
folds the write-ahead log in and empties it, so old page images go too.
Turning faces off still rewrites the whole file.

## Models

Every model file is checked against a fixed SHA-256 before it is used —
CLIP, Moondream and the OCR models as well as the face models — so a file
changed on the server it came from, or on this disk, is refused rather than
run (`tessera_ai::fingerprint`).

## What this does not cover

- **The owner's own photos** stay where they are, as they are: Tessera reads
  them and never rewrites them, and other programs use them too.
- **Exports** (`exports/`) are written to be taken away, and are plain by
  design. So is the one copy of a photo handed to a subscription app for a
  question (deleted when it answers), and what a service brain is sent.
- **Old blocks on disk.** Overwriting a file does not reach copies a
  copy-on-write file system or an SSD keeps; that is why everything written
  from the moment of encryption is encrypted, and why a library from before
  may leave readable traces in free disk space. Full-disk encryption covers
  that.
- **Anyone with the words and a copy** can read the library — which is the
  point of them. And the API token beside the database (`api.token`) lets
  whoever can read it use the open library, as the owner's own account can.
