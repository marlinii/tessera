# Tessera

[![CI](https://github.com/marlinii/tessera/actions/workflows/ci.yml/badge.svg)](https://github.com/marlinii/tessera/actions/workflows/ci.yml)

Local-first photo-intelligence hub — *each photo a tile; together, a life.*

Standalone, it is a private photo library with unusually good search. Connected,
it is your AI's memory of your life — over MCP, under your rules, on your
machine. Nothing leaves it unless you say so. Master specification:
[`docs/spec.md`](docs/spec.md) — every "spec §" in the code and docs is a
section of it.

## Install it (Linux)

```sh
tools/package/linux/build.sh      # → target/package/tessera-<version>-linux-<arch>.tar.gz
```

The tarball is the whole program — daemon with semantic search and text
reading, MCP server, interface, launcher — and installs for one user with no
Rust, Node or root: unpack it and run `./install.sh` (add `--autostart` to
start at login). Then open **Tessera** from the applications menu, or run
`tessera`. The library lives in `~/.local/share/tessera`; uninstalling leaves
it there. See the bundle's `README.txt` for the rest.

## Run it from source

```sh
cd apps/desktop && npm install && npm run build   # build the app once
cd ../.. && cargo run --release -p tessera-server
```

With no path, the library is `~/.local/share/tessera/tessera.db` (or
`$TESSERA_DATA`); pass a database path to use another.

Open the address it prints (default <http://127.0.0.1:4321>). One process
serves the library, the app, and the agent endpoint on one port, bound to
loopback. Point it at a folder from the UI and it imports what is there and
keeps watching for what arrives.

**Tessera has no AI of its own and never downloads a model by itself.**
Descriptions, reading text, tags, search by meaning, faces and Studio's painted
styles are off until you add a *brain* for each on the **Brains** screen: a
model that runs on this computer (you point at it, or press *Get it* after
seeing its size and licence), or a service you connect — llama.cpp, LM Studio
or Ollama on this computer, or OpenAI, Anthropic or any OpenAI-compatible host
with your own key. Anything that would send photos off this computer asks you
first, in a warning you must accept; sensitive photos and vaults are separate
choices inside it, and every photo sent is recorded. See `docs/brains.md`.

To be able to run local models, build them in (the code only — no weights):

```sh
cargo run --release -p tessera-server --features clip,ocr,moondream,faces,studio
```

Switching brains later costs nothing but time: each pass records which provider
produced its facts, so installing a real model re-opens that pass's work and
the library re-reads itself. Originals are untouched, nothing is re-imported,
and your own tags, albums and corrections are never touched.

For agents over stdio instead of HTTP:

```sh
cargo run --release -p tessera-mcp -- --agent claude
```

## What works today

| | |
|---|---|
| **Import** | Recursive walk, BLAKE3 dedup, EXIF, offline reverse-geocoding, thumbnails, burst grouping, quality scoring — plus watched folders, so photos that land on disk arrive on their own, and files that move are followed rather than duplicated |
| **Formats** | JPEG, PNG, GIF, BMP, TIFF, WebP, and camera **RAW** (CR2/CR3/NEF/ARW/DNG/RAF/ORF/RW2 and friends) read through the preview the camera wrote. A file this build cannot read is kept, counted and explained rather than half-imported — and picked up automatically when the decoder learns its format |
| **Search** | Full-text over filenames, places, EXIF, captions, OCR text, tags and colors — and semantic search over CLIP embeddings |
| **Understanding** | OCR (equipment tags, documents), object tags, aesthetic scoring and dominant colors, screenshot/document classification with automatic sensitivity tiering, VLM captions, and cross-photo rollups: trips, gatherings, places, months, years |
| **Places** | Coordinates are named from a bundled dataset of cities of 15,000 and up, which will not guess past 50 km — so on rural work it names nothing. Where a capture app has burnt an address into the frame, the town, county and state are read off the photo instead, and the library says which of the two named it. A misread name is re-spelled by the photos taken around it, which the recogniser never gets wrong the same way twice |
| **Agents** | MCP over stdio and streamable HTTP: read tools, presentation tools that drive the screen, librarian writes, and non-destructive edits — each grantable per agent, every call audited |
| **Vaults** | Named parts of the library you put away. Locked, their photos are absent everywhere; unlocked, they are ordinary photos. You make them, name them, lock them, and say who they are shared with — and deleting one asks what should become of what is inside |
| **Sharing** | Hub to hub over iroh, end to end encrypted. Pair by a one-time invite; share a scope — albums, places, months, tags, folders, less anything left out — with one peer on three dials — what they may do, which pixels, how much of what the library knows — and take it back at any time. Let their agents search a share, or not — their agent asks their hub, which asks yours. Every rule is enforced on your hub, vaulted and sensitive photos never leave it, and every request a peer makes is in its audit |
| **Phones** | An Android app (`apps/android`) that pairs with the library by a QR code (or its text, pasted) and sends the phone's photos to it, originals byte for byte with their location, on Wi-Fi while charging or when asked. At home it reaches the library directly; away, through the owner's relay. Tried on the emulator and on a real tablet (Android 15); scanning, mDNS and Doze are not yet tried on real hardware (`docs/phones.md`) |
| **Faces** | On by default, on this computer only, until the owner turns them off — which deletes every face, name and template. Templates are kept encrypted and are never uploaded, synced, sent to anyone the owner shares with, or given to an agent; sharing photos of someone, or telling an agent about people, asks once first. In Illinois, faces stay off until the owner confirms that getting consent is theirs to do (`docs/faces.md`) |

## Repository layout

| Path | What is there |
|---|---|
| `crates/` | The Rust workspace: every crate below |
| `apps/desktop/` | The interface (Vite, React, TypeScript), served by the daemon; a Tauri shell in `src-tauri/` |
| `apps/android/` | The phone app (Kotlin over `tessera-mobile-ffi`) — building and releasing it: [`apps/android/README.md`](apps/android/README.md) |
| `tools/package/linux/` | The Linux bundle: build, install, uninstall |
| `tools/scale/` | Making and measuring a large test library |
| `docs/` | The specification, and how each part behaves and why |

## Documentation

| | |
|---|---|
| [`docs/spec.md`](docs/spec.md) | The master specification |
| [`docs/backlog.md`](docs/backlog.md) | What real use has shown missing, what was done about it, and what is next |
| [`docs/sharing.md`](docs/sharing.md) | Sharing between hubs: pairing, scopes, relays, what the DHT carries |
| [`docs/phones.md`](docs/phones.md) | The phone app, and how it reaches the library |
| [`docs/vaults.md`](docs/vaults.md) | Vaults |
| [`docs/brains.md`](docs/brains.md) | Adding AI models — on this computer, or a service |
| [`docs/studio.md`](docs/studio.md) | Studio |
| [`docs/exports.md`](docs/exports.md) | Exports and receipts |
| [`docs/security.md`](docs/security.md) | What is encrypted at rest, and with what key |
| [`docs/faces.md`](docs/faces.md), [`faces-consent.md`](docs/faces-consent.md), [`faces-illinois.md`](docs/faces-illinois.md), [`biometric-policy.md`](docs/biometric-policy.md) | Faces: what is kept, what sharing people asks, Illinois, and the written policy |
| [`docs/compliance.md`](docs/compliance.md) | The compliance checklist |
| [`docs/scale-50k.md`](docs/scale-50k.md) | Fifty thousand photos: what they cost |

## Architecture

The crate boundary is the licensing seam: everything below `tessera-ai` has
**zero AI dependencies**, so the free tier is a complete, auditable photo
indexer on its own (spec §4).

| Crate | Role | Tier |
|---|---|---|
| `tessera-core` | Domain types, errors, storage traits | free · AGPL |
| `tessera-store` | SQLite schema, migrations, typed queries | free · AGPL |
| `tessera-index` | Walk, hash, EXIF, geocode, thumbnails, quality, edit rendering | free · AGPL |
| `tessera-mcp` | The MCP server: tools, resources, permission engine, audit | free · AGPL |
| `tessera-share` | Hub-to-hub sharing over iroh: pairing, grants, sealing, relay sync | free · AGPL |
| `tessera-relay` | A self-hostable mailbox that keeps shares, sealed, while a hub is off | free · AGPL |
| `tessera-sync` | Phone to library: pairing a phone, and sending its photos byte for byte, resumably | free · AGPL |
| `tessera-mobile-ffi` | The phone's core, for the Android app (`apps/android`) through UniFFI | free · AGPL |
| `tessera-export` | Signed exports of what the library knows, a signed receipt for every original, and C2PA content credentials on everything the library makes | free · AGPL |
| `tessera-server` | The daemon: HTTP API, live events, watcher, and the app | free · AGPL |
| `tessera-ai` | CLIP, VLM captions, OCR, tagging, faces, rollups | Pro |

Still to come per the roadmap (spec §16): the rest of Phase 5 (see
`docs/backlog.md`). There are no project-hosted relays, and no server of
anyone's that Tessera needs: hubs pair by an invite that carries their
addresses, find each other again there or on the local network, connect
directly where routers allow, and leave shares for each other on a relay
their owner runs — or a friend's. A hub's record in the BitTorrent DHT names
only its relay, never its own IP address, so across the internet a hub is
found by its key alone only when it has one (`docs/sharing.md`, "No one in
the middle").

## Principles the code actually enforces

- **Originals are never modified.** An edit writes a new file and records what
  it was made from; the frame you captured stays byte-for-byte as it is.
- **A sealed vault does not exist.** Not in the timeline, not in what search
  answers, not in any count, not in the brain, and not to any agent — the same
  absence everywhere, so that nothing anywhere says something is missing.
  Unlocked, its photos are ordinary photos again. See
  [`docs/vaults.md`](docs/vaults.md).
- **Sensitivity travels.** A caption over a sensitive photo is still sensitive.
- **Agents propose; you decide.** Every write is denied by default, grantable
  by name per agent, and audited either way.
- **Reachability is not authority.** The daemon binds loopback and refuses
  requests carrying a non-local origin.

## Scale

`docs/scale-50k.md` records what a 50,000-photo library costs and what broke
when one was first run: the import takes 49 minutes, the database 451 MB, the
thumbnail cache 1.6 GB, and a timeline page 3 ms.

## Known gaps

What real use has shown is missing, with what was measured rather than
guessed: [`docs/backlog.md`](docs/backlog.md).

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/desktop && npm ci && npm run build   # what CI checks of the interface
cd apps/desktop && npm run dev               # UI with hot reload, proxying to the daemon
```

CI runs all of these but `dev` on every push (`.github/workflows/ci.yml`),
and builds and lints the phone app whenever it or the crates under it
change (`android.yml`; building it yourself: `apps/android/README.md`).

Demos that prove the passes on real images: `cargo run --release -p tessera-ai
--features clip --example tag_demo -- photo.jpg`, and likewise `clip_demo`,
`moondream_demo`, `ocr_demo`, plus `caption_demo` in `tessera-index`.

## License

The core is **AGPL-3.0-only** (spec §17): the code that touches your files is
inspectable and self-hostable. Paid modules (AI passes, Studio, sharing relays,
enterprise backends) are separate and proprietary.
