# Security at rest

All library data is protected to the same standard as face data. This
document describes what is encrypted, with which key, and what is not
covered.

## The library key

Everything the library stores (captions, recognized text, places, names,
albums, corrections, shares and their keys, the agent audit log and the
hub's own identity) is in one SQLite database encrypted with **SQLCipher**
(AES-256 with per-page authentication, including the write-ahead log).
Thumbnails are encrypted with the same key (XChaCha20-Poly1305,
`tessera_core::sealed`) and named by a keyed hash, so a copy of the folder
reveals neither the images nor which photos the library contains.

The key is 256 random bits, encoded as the owner's 24 recovery words (BIP 39
English; the last word includes a checksum, so a mistyped word is detected).
The database key and the file key are derived from it with
`blake3::derive_key`, using a separate context for each. The key never
changes, which means:

- the recovery words open every backup of the library, from any date;
- on another computer, or when the keychain no longer has the key, the
  library starts **locked** and is opened with the words (`unlock.rs`), after
  which the keychain stores the key again;
- the system keychain (macOS Keychain, Windows Credential Manager or the
  Secret Service) only saves the owner from typing the words. On a computer
  without one, set `TESSERA_LIBRARY_KEY_FILE` to a key file.

The keychain entry for a library is identified by a random id stored in
`<database>.keyid`. The id moves with the library folder and contains no
information about the library.

## Photo files stored by the library

Some photos exist only in the library's own folder:

- `received/`: photos sent by peers
- `mirror/`: originals collected from peers' shares for offline viewing
- `rescued/`: photos extracted from screenshots
- `tessera-edits/`: drafts and committed edits from the editor and Studio
- `phones/`: photos uploaded from the owner's phones (see
  [phones](phones.md))

In an encrypted library these folders are sealed (`tessera_core::sealed`,
`tessera_server::held`). Every file written there, including photos, drafts,
edit notes and mirrored shares, is encrypted with the file key, written in
full, readable only by the owner's account, and named by a keyed hash. The
folder therefore reveals neither the images nor their origin. Every code
path that reads photos (decoding, hashing, serving, sharing and exporting)
decrypts sealed files and reads the owner's own photos unchanged.

Files written before sealing was introduced are sealed at the next start,
before anything reads them. A photo is copied to a sealed file under a keyed
name and its record is updated, and only then is the plain file overwritten
and removed. Other files are sealed in place, with the sealed copy written
before the plain bytes are overwritten.

**The key is never held only in memory.** If the keychain cannot store the
key, the library stays unencrypted and every screen says so, rather than
being encrypted with a key that could be lost. Encryption happens at the
first start where the keychain works. Until the owner types back three of
the recovery words (in Security, in the app), every screen reminds them to
write the words down.

**Existing unencrypted libraries** are encrypted the first time they open.
The database is exported into an encrypted copy, the copy is verified table
by table (row counts for every table, including the full-text index's
internal tables) and opened through a separate connection, and only then is
the original overwritten and removed. An interrupted export is discarded and
restarted, and a verified copy found at startup is moved into place.
Existing thumbnails are sealed in the background and the old files
overwritten. The hub key moves from `hub.key` into the database, so peers
recognize a restored library as the hub they paired with.

## The face key

Face templates are additionally encrypted with the face key, which has no
recovery words and is stored only in the keychain. Turning faces off
destroys this key first, so a backup opened with the recovery words still
contains no readable templates from before. A library restored on another
computer detects faces again, and names and decisions are kept.

## Deletion

`PRAGMA secure_delete` is enabled on every connection, so deleted data is
overwritten in the database file rather than only unlinked. Every five
minutes the daemon checkpoints and truncates the write-ahead log, which
removes old page images as well. Turning faces off also rewrites the whole
database file.

## Models

Every model file, including CLIP, Moondream, the OCR models and the face
models, is checked against a pinned SHA-256 hash before use, so a file that
was changed on its download server or on disk is refused
(`tessera_ai::fingerprint`).

## Not covered

- **The owner's own photos** are left where they are, unmodified. Tessera
  reads them but never rewrites them, and other programs use them too.
- **Exports** (`exports/`) are meant to be taken elsewhere and are not
  encrypted. The same applies to the temporary copy of a photo given to a
  subscription app for one request (deleted when it answers) and to
  anything sent to a hosted provider.
- **Old blocks on disk.** Overwriting a file does not remove copies kept by a
  copy-on-write file system or an SSD. Everything written after encryption
  is enabled is encrypted, but a library that existed before may leave
  readable data in free disk space. Full-disk encryption covers this case.
- **The recovery words** let anyone with a copy of the library read it, by
  design. The API token beside the database (`api.token`) gives whoever can
  read it the same access to the open library as the owner's account.
