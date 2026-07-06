# Tessera

Local-first photo-intelligence hub — *each photo a tile; together, a life.*

Standalone, it's the most private photo app with the smartest search. Connected,
it's your AI's memory of your life. See the master specification:
[`../Idea/Tessera-master-spec.md`](../Idea/Tessera-master-spec.md).

## Status — Phase 1, Sprint 1

The **zero-AI, free/open (AGPL-3.0) standalone core**: domain model, SQLite schema,
and the typed query API. No AI dependencies live in these crates — that boundary is
the free/paid licensing seam (spec §4).

| Crate | Role |
|---|---|
| `tessera-core` | Domain types, config, error taxonomy, storage traits (`PhotoStore`, `AlbumStore`) |
| `tessera-store` | SQLite schema + migrations + typed query API implementing those traits |

Later phases add `tessera-index` (ingest / hash / EXIF / geocode), `tessera-ai`,
`tessera-mcp`, `tessera-sync`, `tessera-share`, `tessera-mobile-ffi`, and
`tessera-server` (the daemon) — see spec §4.

## Build

```sh
cargo test --workspace
cargo run -p tessera-store --example demo
```

## License

Core is **AGPL-3.0-only** (spec §17). Paid modules (AI passes, Studio, sharing
relays, enterprise backends) are separate and proprietary.
