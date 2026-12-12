# Tessera

[![CI](https://github.com/marlinii/tessera/actions/workflows/ci.yml/badge.svg)](https://github.com/marlinii/tessera/actions/workflows/ci.yml)

Tessera is a local-first photo library with search, indexing and an MCP
server, so AI agents can work with the library under rules the owner sets.
Everything runs on the owner's computer, and nothing leaves it without the
owner's permission.

The design is described in the master specification,
[`docs/spec.md`](docs/spec.md). References to "spec §" in the code and docs
point to sections of that document.

## Install (Linux)

```sh
tools/package/linux/build.sh      # produces target/package/tessera-<version>-linux-<arch>.tar.gz
```

The tarball contains the daemon, the MCP server, the interface and a
launcher. It installs for one user and needs no Rust, Node or root access:
unpack it and run `./install.sh` (add `--autostart` to start at login). Then
open **Tessera** from the applications menu or run `tessera`. The library is
stored in `~/.local/share/tessera`, and uninstalling leaves it in place. The
bundle's `README.txt` covers the rest.

## Run from source

```sh
cd apps/desktop && npm install && npm run build   # build the interface once
cd ../.. && cargo run --release -p tessera-server
```

By default the library is `~/.local/share/tessera/tessera.db` (or
`$TESSERA_DATA`). Pass a database path to use a different one.

Open the address the daemon prints (by default <http://127.0.0.1:4321>). One
process serves the API, the interface and the MCP endpoint on a single
loopback port. Add a folder from the interface to import it; the daemon then
watches it for new files.

**Tessera does not bundle any AI models and never downloads one on its own.**
Captions, text recognition, tags, semantic search, faces and Studio styles
stay off until the owner adds a provider for each on the **Brains** screen.
A provider can be a local model (selected from disk, or downloaded with
*Get it* after its size and licence are shown), a local server such as
llama.cpp, LM Studio or Ollama, or a hosted service such as OpenAI, Anthropic
or any OpenAI-compatible API, used with the owner's own key. Before any photo
is sent off the computer, Tessera shows a warning that must be accepted.
Sensitive photos and vaults are separate opt-ins, and every photo sent is
recorded. See [`docs/brains.md`](docs/brains.md).

To run local models, build with the model code enabled (weights are not
included):

```sh
cargo run --release -p tessera-server --features clip,ocr,moondream,faces,studio
```

Changing providers later only costs processing time. Each pass records the
provider that produced its results, so installing a new model re-runs that
pass. Originals are not modified, nothing is re-imported, and the owner's
tags, albums and corrections are kept.

To connect an agent over stdio instead of HTTP:

```sh
cargo run --release -p tessera-mcp -- --agent claude
```

## Features

| | |
|---|---|
| **Import** | Recursive folder scan, BLAKE3 deduplication, EXIF, offline reverse geocoding, thumbnails, burst grouping and quality scoring. Watched folders import new files automatically, and moved files are tracked instead of imported twice |
| **Formats** | JPEG, PNG, GIF, BMP, TIFF, WebP and camera RAW (CR2, CR3, NEF, ARW, DNG, RAF, ORF, RW2 and others, read through the embedded preview). Files that cannot be decoded are kept and listed with the reason, and are retried when a newer decoder supports them |
| **Search** | Full-text search over file names, places, EXIF, captions, recognized text, tags and colors, plus semantic search over CLIP embeddings |
| **Analysis** | Text recognition, object tags, aesthetic scores, dominant colors, screenshot and document detection with automatic sensitivity tiers, VLM captions, and summaries of trips, gatherings, places, months and years |
| **Places** | Coordinates are named from a bundled list of cities with 15,000 or more people, within 50 km, which leaves many rural photos unnamed. When a capture app has printed an address on the photo, the town, county and state are read from that text instead, and the library records which source was used. Misread names are corrected by comparing nearby photos |
| **Agents** | MCP over stdio and streamable HTTP: read tools, presentation tools that control the interface, library write tools and non-destructive edits. Each tool can be granted per agent, and every call is audited |
| **Vaults** | Named collections the owner can lock. While a vault is locked, its photos are hidden from every view, search, count and agent. Unlocked, they behave like any other photo. Deleting a vault requires choosing what happens to its photos |
| **Sharing** | Hub-to-hub sharing over iroh with end-to-end encryption. Hubs pair with a one-time invite. A share covers a scope (albums, places, date ranges, tags and folders, minus exclusions) and sets what the peer may do, which image sizes they receive and how much metadata they see. Shares can be revoked at any time. A peer's agents can be allowed to search a share through the peer's own hub. All rules are enforced on the owner's hub, vaulted and sensitive photos are never sent, and every peer request is audited |
| **Phones** | An Android app (`apps/android`) pairs with the library by QR code or pasted code and uploads the phone's photos unmodified, including location data, over Wi-Fi while charging or on demand. It connects directly on the local network and through the owner's relay elsewhere. Tested on the emulator and on a tablet running Android 15. QR scanning, mDNS discovery and Doze behavior are not yet tested on hardware (see [`docs/phones.md`](docs/phones.md)) |
| **Faces** | Enabled by default and processed only on this computer. Turning faces off deletes all faces, names and templates. Templates are stored encrypted and are never uploaded, synced, shared with peers or given to agents. Sharing photos of a person, or giving an agent information about people, requires a one-time consent. In Illinois, faces stay off until the owner confirms they are responsible for obtaining consent (see [`docs/faces.md`](docs/faces.md)) |

## Repository layout

| Path | Contents |
|---|---|
| `crates/` | The Rust workspace (crates listed below) |
| `apps/desktop/` | The interface (Vite, React, TypeScript), served by the daemon, with a Tauri shell in `src-tauri/` |
| `apps/android/` | The Android app (Kotlin over `tessera-mobile-ffi`). Build and release steps: [`apps/android/README.md`](apps/android/README.md) |
| `tools/package/linux/` | Linux bundle build, install and uninstall scripts |
| `tools/scale/` | Scripts for building and measuring a large test library |
| `docs/` | The specification and per-feature documentation |

## Documentation

| | |
|---|---|
| [`docs/spec.md`](docs/spec.md) | Master specification |
| [`docs/backlog.md`](docs/backlog.md) | Issues found in testing, how they were addressed, and planned work |
| [`docs/sharing.md`](docs/sharing.md) | Sharing between hubs: pairing, scopes, relays and DHT records |
| [`docs/phones.md`](docs/phones.md) | The phone app and how it connects to the library |
| [`docs/vaults.md`](docs/vaults.md) | Vaults |
| [`docs/brains.md`](docs/brains.md) | Adding AI providers, local or hosted |
| [`docs/studio.md`](docs/studio.md) | Studio |
| [`docs/exports.md`](docs/exports.md) | Exports and receipts |
| [`docs/security.md`](docs/security.md) | Encryption at rest and key storage |
| [`docs/faces.md`](docs/faces.md), [`faces-consent.md`](docs/faces-consent.md), [`faces-illinois.md`](docs/faces-illinois.md), [`biometric-policy.md`](docs/biometric-policy.md) | Faces: what is stored, consent for sharing, Illinois, and the biometric policy |
| [`docs/compliance.md`](docs/compliance.md) | Compliance checklist |
| [`docs/scale-50k.md`](docs/scale-50k.md) | Measurements from a 50,000-photo library |

## Architecture

The crate boundary is also the licensing boundary. Nothing below `tessera-ai`
depends on AI code, so the free tier is a complete photo indexer that can be
audited on its own (spec §4).

| Crate | Role | Tier |
|---|---|---|
| `tessera-core` | Domain types, errors, storage traits | free · AGPL |
| `tessera-store` | SQLite schema, migrations, typed queries | free · AGPL |
| `tessera-index` | Scanning, hashing, EXIF, geocoding, thumbnails, quality, edit rendering | free · AGPL |
| `tessera-mcp` | MCP server: tools, resources, permission engine, audit log | free · AGPL |
| `tessera-share` | Hub-to-hub sharing over iroh: pairing, grants, sealing, relay sync | free · AGPL |
| `tessera-relay` | Self-hostable relay that stores sealed shares while a hub is offline | free · AGPL |
| `tessera-sync` | Phone pairing and resumable photo upload | free · AGPL |
| `tessera-mobile-ffi` | Phone core for the Android app, exposed through UniFFI | free · AGPL |
| `tessera-export` | Signed exports, per-photo receipts and C2PA content credentials | free · AGPL |
| `tessera-server` | Daemon: HTTP API, event stream, folder watcher, interface | free · AGPL |
| `tessera-ai` | CLIP, VLM captions, OCR, tagging, faces, summaries | Pro |

The remaining roadmap item is the rest of Phase 5 (spec §16, and
[`docs/backlog.md`](docs/backlog.md)).

Tessera does not depend on any project-run servers or relays. Hubs pair with
an invite that contains their addresses, find each other again through the
Mainline DHT or mDNS on the local network, connect directly when the network
allows it, and leave shares for each other on a relay run by the owner or
someone they trust. A hub's DHT record contains only its relay, never its IP
address, so a hub can be found over the internet by its key only if it has a
relay (see "No one in the middle" in [`docs/sharing.md`](docs/sharing.md)).

## Design rules

- **Originals are never modified.** Edits are written to a new file that
  records its source.
- **Locked vaults are invisible.** Their photos are excluded from the
  timeline, search results, counts, summaries and agent responses, so
  nothing indicates that anything is hidden. See
  [`docs/vaults.md`](docs/vaults.md).
- **Sensitivity is inherited.** Data derived from a sensitive photo, such as
  its caption, is also sensitive.
- **Agents propose, the owner decides.** Every write tool is denied by
  default, can be granted per agent, and is audited either way.
- **Local access only.** The daemon binds to loopback and rejects requests
  with a non-local origin.

## Scale

[`docs/scale-50k.md`](docs/scale-50k.md) records the cost of a 50,000-photo
library and the issues found on the first run: import takes 49 minutes, the
database is 451 MB, the thumbnail cache is 1.6 GB, and a timeline page loads
in 3 ms.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/desktop && npm ci && npm run build   # interface build, as checked in CI
cd apps/desktop && npm run dev               # interface with hot reload, proxied to the daemon
```

CI runs everything above except `dev` on every push
(`.github/workflows/ci.yml`). The Android app is built and linted when it or
the crates it depends on change (`.github/workflows/android.yml`). To build it
locally, see [`apps/android/README.md`](apps/android/README.md).

Example programs run individual passes on real images, for example
`cargo run --release -p tessera-ai --features clip --example tag_demo -- photo.jpg`.
The others are `clip_demo`, `moondream_demo` and `ocr_demo` in `tessera-ai`,
and `caption_demo` in `tessera-index`.

## License

The core is licensed under **AGPL-3.0-only** (spec §17), so the code that
handles the owner's files can be inspected and self-hosted. Paid modules (AI
passes, Studio and enterprise backends) are separate and proprietary.
