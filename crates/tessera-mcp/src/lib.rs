//! # tessera-mcp
//!
//! The MCP server (spec §8): Tessera's library exposed to any agent harness
//! over **stdio JSON-RPC** (newline-delimited, per the MCP stdio transport).
//! This crate is part of the AGPL core — it consumes the zero-AI store traits
//! only, so keyword search, brain reads, and vector math all work without the
//! Pro tier loaded.
//!
//! v1 ships the granted-by-default **read tools** (spec §8.1); the tiered
//! contract (§7.2) makes `get_overview` / `get_summary` the natural cheap
//! first calls. Vaulted photos are invisible through every tool, regardless
//! of arguments (Design Law 6).
//!
//! The protocol is transport-free: [`dispatch`] takes a JSON-RPC message and
//! returns one. [`McpServer`] frames it over stdio for local harnesses; the
//! daemon serves the same function over streamable HTTP for networked ones
//! (spec §8) — one permission engine, one audit log, two pipes.
#![forbid(unsafe_code)]

pub mod protocol;
pub mod resources;
pub mod tools;

use tessera_core::{
    AlbumStore, AppearanceStore, BrainStore, CaptionStore, FaceStore, OcrStore, PhotoStore,
    PolicyStore, TagStore, VectorStore,
};

pub use protocol::{dispatch, McpServer, PROTOCOL_VERSION};

/// A store offering the whole library surface the MCP server reads and
/// writes. Blanket-implemented, so any backend satisfying the parts satisfies
/// this: it exists to name the set once instead of repeating ten bounds at
/// every call site (and to make adding an extractor's store a one-line change).
pub trait Library:
    PhotoStore
    + AlbumStore
    + CaptionStore
    + OcrStore
    + BrainStore
    + VectorStore
    + PolicyStore
    + FaceStore
    + TagStore
    + AppearanceStore
{
}

impl<T> Library for T where
    T: PhotoStore
        + AlbumStore
        + CaptionStore
        + OcrStore
        + BrainStore
        + VectorStore
        + PolicyStore
        + FaceStore
        + TagStore
        + AppearanceStore
{
}
