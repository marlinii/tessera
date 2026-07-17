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
#![forbid(unsafe_code)]

pub mod protocol;
pub mod resources;
pub mod tools;

pub use protocol::McpServer;
