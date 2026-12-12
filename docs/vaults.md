# Vaults

A vault is a named collection of photos that the owner can lock. The owner
creates, names and locks vaults and decides who they are shared with. A
photo belongs to at most one vault.

**The lock alone decides visibility.** While a vault is locked, its photos
are excluded from the timeline, search results, counts, summaries and every
agent. While it is unlocked, they behave like any other photo, and all of
their metadata is visible to the owner.

The exclusion is the same everywhere on purpose. If a vault hid photos from
the grid but still counted them, or blocked their images but served their
text, it would reveal that something was hidden.

## Differences from the spec

The master spec (§9.1, Design Law 6) makes `vaulted` the highest level of a
sensitivity ladder and says vaulted content is *"excluded from everything,
period — federation, spaces, exports, cloud inference, and (by default)
local agents — regardless of any grant"*.

The implementation differs in three ways:

1. **Vaults are containers, not a sensitivity tier.** A single boolean gave
   one hidden area with no name and no structure. The owner can create as
   many vaults as they want.
2. **A vault can be shared.** Under the spec's rule a vault could never be
   shown to anyone. Sharing makes the exclusion precise instead of absolute:
   the vault is invisible to everyone except the peers the owner chooses.
3. **A vault can be sent to a hosted AI provider if the owner allows it**
   (owner's decision, 2026-11-16; see `docs/brains.md`). This is never the
   default. It is a separate checkbox in the cloud warning, with the
   strongest wording of the options, and only photos in an unlocked vault
   are sent, as with sharing. Every photo sent is recorded.

What has not changed is how a hidden vault appears from outside. A peer the
vault is not shared with is never told that it is empty, that access was
refused, or that it exists (spec line 325). Nothing in search, counts or
summaries reachable by their queries reflects it. A vault they cannot see is
indistinguishable from one that was never created.

## Enforcement

A single predicate, `SqliteStore::visible`, is applied by every query that
answers what the library contains. Single-photo reads go through
`get_visible_photo`.

Previously the rule was written by hand in nine queries and missing from
thirty. As a result, a vaulted frame could represent a burst in the grid
while the same daemon refused to serve its image, and `/api/photos/:id`
returned a vaulted photo's location, EXIF, recognized text and captions.
Centralizing the predicate prevents that kind of drift.

`PhotoStore::get_photo` still returns everything, because the enrichment
passes must be able to process photos in vaults. Locking a vault hides its
photos; it does not stop the library from analyzing them.

## Stricter than the lock

- **Faces.** Photos in a vault are never processed for faces, locked or not.
  Face clusters span photos, so a face embedded while the vault was open
  would remain in its cluster after the vault was locked again.
- **Summaries.** Pass 4 skips vaulted photos for the same reason, and
  because a summary is stored as text. A summary generated while a vault was
  open would remain in the table after it was locked, and locking could not
  remove it.
- **Agents.** By default no agent sees vaulted photos, locked or not.
  Unlocking a vault is for the owner, not for every connected agent. The
  owner can grant one agent access to one vault (spec §9.1) from that
  agent's page. The grant is stored as `vault:{id}` alongside the agent's
  tool rules and is cleared with them. The agent can see into the vault only
  while it is unlocked (the grant controls who may look, the lock controls
  whether anyone can), and only through read tools. It cannot tag, edit,
  change the sensitivity of, or display on the owner's screen what it sees.
  The knowledge graph and context resources never include vaulted photos.
  Deleting a vault deletes every grant to it, so a later vault that reuses
  the id inherits nothing.

## Sharing a vault

A vault is shared like anything else: with a share to one peer whose scope
names the vault (`Selection::vault`; on the Sharing screen, the first menu
of a row lists vaults below albums). Three rules apply in addition to the
usual ones (`docs/sharing.md`):

- **Only a share that names the vault includes its photos.** A share of a
  place, album or folder never includes a vaulted photo, locked or not, even
  if the photo was taken at that place or is in that album.
- **Only while the vault is unlocked.** The lock applies to peers exactly as
  it does to the owner and to agents: the share controls who may look, the
  lock controls whether anyone can. While locked, the share is empty, and a
  peer requesting a photo by hash is told it does not exist.
- **Only over a live connection, never through a relay.** Relay contents are
  read while the owner is offline, which is when vaults are usually locked
  again (on restart, by default). Nothing from a vault is ever placed on a
  relay, and a peer browsing a share offline sees none of it.

Sensitive photos are excluded even inside a shared vault. A peer the vault
is not shared with learns nothing: not its name, and not that one of their
shares omits something. The owner's own view shows how many photos are
shared while the vault is unlocked, so a share of a locked vault is shown as
locked rather than empty.

**Deleting a vault ends every share of it.** The shares are revoked, so the
audit log still records what was shared. After deletion the photos may be
back in the library or in another vault, and the owner shared the vault, not
wherever its photos ended up. SQLite also reuses a deleted vault's id for the
next vault, which must not inherit a share the owner never created for it.

The free-text "shared with" field from before peers existed was removed in
migration 0024. It was never used for anything, and its contents were not
converted into shares, since a typed name is not a grant.

## Decisions left to the owner

- **Deleting a vault** requires choosing what happens to its photos: return
  them to the library, move them to another vault, or remove them from the
  library. There is no default, because the obvious readings of "delete this
  vault" are opposites. Removing them deletes the library's records only and
  does not touch the files on disk. Tessera can forget a photo but never
  deletes the owner's files.
- **Re-locking on restart** is a per-vault setting, on by default. A vault
  left open deliberately and one left open by mistake look the same to the
  software.

## Not built

- **Offline access to a shared vault.** Shared vaults work only over live
  connections, by design. Supporting relays would need the lock to apply
  there as well, for example with keys handed out on unlock and rotated on
  lock. That would be a separate piece of work, if it is ever needed.
