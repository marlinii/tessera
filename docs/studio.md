# Studio

Studio makes a new picture from one you have: restores it, redraws it in a
style, gives it more room (master spec §11). It never changes the original,
it never keeps anything you have not looked at and said yes to, and — the
part everything else is built around — **it never lets a made picture pass as
a taken one** (Design Law 8).

## What it does today

| | what you get |
|---|---|
| **Restore** | a faded print's tones back, a colour cast out, a soft scan firmed up; "and enlarge" doubles a small picture |
| **Redraw** | mono, sepia, vivid, ink, poster |
| **Give it room** | the whole picture, centred on a canvas of the shape you ask for (1:1, 4:5, 3:2, 16:9, 9:16), with a soft blur of itself around it |

This is the provider every build has, `PixelStudio`: arithmetic on the pixels
that are there, no model, no weights. It cannot invent a face, a sky or a
detail that was not photographed, so what it makes is **edited**, not
generated, and is labelled that way. On a 12-megapixel photo each takes one
to two seconds.

## The generative provider

A **painting brain** adds four **painted styles** — watercolour, oil, pencil,
storybook — made by a real model: Stable Diffusion 1.5, image-to-image, in pure
Rust on the CPU (`tessera_ai::DiffusionStudio`). It is a local model on the
Brains screen (`docs/brains.md`): built in with the `studio` feature (the
package default), but its weights are downloaded only when the owner presses
*Get it* there, after seeing its size and licence.

- **Everything it makes is generated**, and labelled so for good. It does not
  only change how a photo is drawn: on a photo of two utility poles it turned
  the second pole into tree trunks and removed the wires. That is what the
  label is for.
- **Nobody types a prompt.** Each style's words to the model are fixed in the
  code, so a style can redraw the picture you have and cannot be asked for a
  different one.
- **Restore and the plain styles stay with the pixel provider** even in this
  build. Restoring must not invent, and this model invents.
- **Give it room — painted.** With the painting brain's inpainting model on
  this computer (part of *Get it*, 1.7 GB more), expanding a photo no longer
  fills the new room with a blur of itself: the model is shown the photo and
  where it ends, and paints what lies beyond, from nothing, under fixed words
  ("the scene continuing naturally beyond the frame"). The photo itself is put
  back over the middle from the original, sharper than the model's copy, with
  a few pixels of its edge left to the model so the join is not a hard line.
  Everything around it is invented, so the result is **generated**. Without
  that file, expand falls back to the blur and stays *edited*.
  On a pole photo, 3:4 → 16:9: 1024×640 in 209 s on this CPU. The painted
  sides continue the trees, sky and wires convincingly — and also continue
  the photo's stamped map inset sideways, as if it were part of the scene.
  That is what invention looks like, and why it is labelled.
- **It is slow and it is big.** About 2.1 GB of weights, fetched only when
  the owner asks for them on the Brains screen, each file checked against a
  pinned SHA-256. On this 12-core CPU, about three and a half minutes
  a picture (measured: 196–220 s). It draws at 512 pixels on the long side and the result is
  enlarged to twice that.
- **The model has its own licence** (CreativeML OpenRAIL-M), with use
  restrictions that are the owner's to read — the Brains screen shows it, and
  links its page, before asking whether to download it. Tessera never fetches
  it otherwise.

## How a picture gets made

1. You ask, from a photo's panel (**Studio**), or an agent you have allowed
   asks (`restore_photo`, `stylize`, `expand_photo` — off until you turn them
   on, on the Agents screen).
2. You are shown a **draft**. It says what was done and whether a model
   generated it — before you choose, not after.
3. **Keep it** adds a new photo beside the original; **Discard** throws the
   draft away. An agent cannot keep one unless you have separately allowed it
   to write (`commit_edit`).

The kept picture inherits the original's date, place and sensitivity — an
edit of a sensitive photo is sensitive. It is written into the library's own
`tessera-edits` folder, never into your photo folders.

## How a made picture says what it is

Three places, written at the moment it is kept:

- **In the library.** The record of what it was made from gains what made it
  (`model`), whether a trained model generated any of it (`generated`), and
  whether the file carries a credential (`credentialed`) — migration 0038.
- **On the screen.** Every tile of a made picture is badged — *edited*, or a
  loud *✦ generated* — everywhere photos are listed, and its panel says the
  same in a sentence, with a link to the original.
- **Inside the file.** A signed **C2PA manifest** (Content Credentials): what
  was done, by what, the original's content hash, and the standard
  `digitalSourceType` — `algorithmicMedia` for an edit,
  `compositeWithTrainedAlgorithmicMedia` when a model generated it. Software
  that reads Content Credentials reads it.

**Generated is for good.** Whatever is made from a generated picture — a
caption drawn on it, a plain filter — is generated too. The label cannot be
washed out by making a copy.

And two places it follows the picture:

- **Exports.** A generated picture is never written to `captions.jsonl` — a
  model trained on it would learn a made thing as a real one. In the graph it
  stays, saying what it is and what it was made from.
- **Shares.** Every photo listed to a peer says `made: edited|generated`
  when it is one, at every level of sharing — a preview has no room for a
  credential, and a generated picture must not arrive looking like a
  photograph. The peer's screen says "generated by a model — not a
  photograph" under it. A peer sent the original gets the credential too.
- **Other people's files.** `GET /api/photos/:id/provenance` reads the
  credential in *any* photo's file. A photo that arrives saying a model
  generated it is shown saying so, whoever made it.

## Who signs, and what "untrusted" means

C2PA wants an X.509 certificate. Nobody issues Tessera libraries
certificates, and a project that hosts nothing (see `docs/sharing.md`) is not
going to run an authority. So the library makes its own: a root made once,
and under it a certificate whose public key **is the hub key** — the key
other hubs pair with. The chain is kept in the library's (encrypted)
database; the root's private key is used once and dropped.

What follows from that:

- Other software will report the credential as *valid, from a signer it does
  not recognise*. That is true and is what it should say.
- To a hub you have paired with, the signer is known exactly — it is the key
  they paired with — and Tessera says "signed by Laura's library".
- The credential still proves the two things that matter without any
  authority: the picture has not been changed since it was signed, and it
  says what it is. A changed file reads as "no longer matches the picture".

Nothing about this touches the network: no timestamp authority, no trust
list download, no revocation lookup. The C2PA library is built without its
network features. Of the original, only its content hash is embedded — no
thumbnail, no file name, no path.

A library with no hub key yet (sharing has never started) keeps pictures
without a credential and says so; the library's own record and the badge are
there regardless.

## Not built

- **Generative restoration and colourising.** Rebuilding missing detail in a
  damaged scan needs a mask of the damage, which nothing makes yet.
- **Composites** (`generate_composite`). Needs an inpainting model and the
  face layer together, and its own answer to "may this person be put into a
  picture" — not a thing to add quietly.
- **Credentials on exports' pictures** beyond what the files already carry,
  and a credential for an ordinary photo that was only ever taken in
  (receipts cover that: `docs/exports.md`).
