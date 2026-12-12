# Studio

Studio creates new images from existing photos: restoring them, redrawing
them in a style, or extending the canvas (master spec §11). It never modifies
the original, never keeps a result the owner has not reviewed and accepted,
and **never lets a generated image pass as a photograph** (Design Law 8).

## Features

| | Result |
|---|---|
| **Restore** | Restores faded tones, removes color casts and sharpens soft scans. "And enlarge" doubles the size of small images |
| **Redraw** | Mono, sepia, vivid, ink and poster styles |
| **Expand** | Places the whole photo centered on a canvas of the chosen aspect ratio (1:1, 4:5, 3:2, 16:9, 9:16), filled with a blurred copy of the photo |

These are provided by `PixelStudio`, which is included in every build. It
works only on existing pixels, with no model or weights, so it cannot invent
faces, skies or detail that was not photographed. Its output is labeled
**edited**, not generated. Each operation takes one to two seconds on a
12-megapixel photo.

## Generative provider

A painting provider adds four **painted styles** (watercolor, oil, pencil and
storybook) produced by Stable Diffusion 1.5 in image-to-image mode, running
in Rust on the CPU (`tessera_ai::DiffusionStudio`). It appears as a local
model on the Brains screen (`docs/brains.md`). The code is included with the
`studio` feature (on by default in the package), but the weights are
downloaded only when the owner presses *Get it*, after the size and licence
are shown.

- **All output is labeled generated, permanently.** The model does more than
  restyle: on a photo of two utility poles it turned the second pole into
  tree trunks and removed the wires. The label exists for exactly this.
- **There is no prompt input.** Each style's prompt is fixed in the code, so
  a style can only redraw the given image and cannot be asked for something
  else.
- **Restore and the plain styles always use the pixel provider**, even when
  the model is installed, because restoration must not invent content.
- **Painted expand.** When the inpainting model is installed (part of *Get
  it*, 1.7 GB more), expand no longer fills the new area with a blur.
  Instead the model receives the photo and a mask of the new area and paints
  it with a fixed prompt ("the scene continuing naturally beyond the frame").
  The original photo is then composited back over the center at full
  quality, leaving a few pixels of overlap to the model so the seam is not
  visible. Since the surrounding area is invented, the result is labeled
  **generated**. Without the inpainting model, expand uses the blur and the
  result stays *edited*. Measured on a pole photo expanded from 3:4 to 16:9:
  1024×640 in 209 s on the test CPU. The painted areas continued the trees,
  sky and wires convincingly, and also extended the photo's printed map inset
  as if it were part of the scene.
- **It is slow and large.** The weights are about 2.1 GB, downloaded only
  on request from the Brains screen, and each file is checked against a
  pinned SHA-256. On a 12-core CPU an image takes about three and a half
  minutes (measured 196 to 220 s). The model works at 512 pixels on the long
  side, and the result is upscaled by two.
- **The model has its own licence** (CreativeML OpenRAIL-M) with use
  restrictions. The Brains screen shows the licence and links to it before
  asking whether to download. Tessera never downloads the model otherwise.

## Workflow

1. The owner starts an operation from a photo's panel (**Studio**), or an
   allowed agent requests one (`restore_photo`, `stylize`, `expand_photo`;
   all off until enabled on the Agents screen).
2. A **draft** is shown, stating what was done and whether a model generated
   it, before the owner decides.
3. **Keep** adds the result as a new photo next to the original, and
   **Discard** deletes the draft. An agent can only keep a result if it has
   also been granted write access (`commit_edit`).

The saved image inherits the original's date, place and sensitivity, so an
edit of a sensitive photo is also sensitive. It is written to the library's
own `tessera-edits` folder, never to the owner's photo folders.

## Labeling

Three labels are written when a result is kept:

- **In the library.** The edit record stores the model that produced it
  (`model`), whether a trained model generated any part of it
  (`generated`), and whether the file contains a credential
  (`credentialed`). See migration 0038.
- **In the interface.** Every tile of a created image carries a badge,
  *edited* or a prominent *✦ generated*, wherever photos are listed. The
  detail panel states the same and links to the original.
- **In the file.** A signed **C2PA manifest** (Content Credentials) records
  the operation, the provider, the original's content hash and the standard
  `digitalSourceType`: `algorithmicMedia` for edits and
  `compositeWithTrainedAlgorithmicMedia` for generated images. Any software
  that reads Content Credentials can read it.

**The generated label is inherited.** Anything made from a generated image,
such as a caption drawn on it or a plain filter, is also labeled generated,
so copying cannot remove the label.

The label also follows the image elsewhere:

- **Exports.** Generated images are never written to `captions.jsonl`,
  because a model trained on them would learn generated content as real. In
  the graph they are kept, with their label and source.
- **Shares.** Every photo listed to a peer includes `made: edited|generated`
  where applicable, at every sharing level, because a preview has no room
  for a credential and a generated image must not look like a photograph.
  The peer's interface shows "generated by a model — not a photograph" below
  it. A peer who receives the original also receives the credential.
- **Files from elsewhere.** `GET /api/photos/:id/provenance` reads the
  credential in any photo file. A photo that arrives with a credential
  stating it was generated is shown as generated, whoever created it.

## Signing and trust

C2PA requires an X.509 certificate. No authority issues certificates to
Tessera libraries, and the project does not run servers (see
`docs/sharing.md`), so it will not run a certificate authority either. Each
library creates its own: a root certificate, created once, and under it a
certificate whose public key **is the hub key**, the key other hubs pair
with. The chain is stored in the library's encrypted database, and the root's
private key is discarded after use.

As a result:

- Other software reports the credential as valid but from an unrecognized
  signer, which is accurate.
- For a paired hub, the signer is known exactly, since it is the key they
  paired with, and Tessera shows "signed by <name>'s library".
- Without any authority, the credential still proves that the image has not
  changed since it was signed and states what it is. A modified file is
  reported as "no longer matches the picture".

None of this uses the network: there is no timestamp authority, trust list
download or revocation check, and the C2PA library is built without its
network features. Only the original's content hash is embedded; no
thumbnail, file name or path.

A library without a hub key (sharing has never been started) saves results
without a credential and says so. The library record and the badge are
written either way.

## Not built

- **Generative restoration and colorizing.** Reconstructing missing detail in
  a damaged scan needs a mask of the damage, which nothing produces yet.
- **Composites** (`generate_composite`). These need an inpainting model and
  the face layer together, and a policy on whether a person may be placed
  into an image. That requires an explicit decision.
- **Credentials for exported images** beyond those the files already carry,
  and credentials for ordinary imported photos (receipts cover those; see
  `docs/exports.md`).
