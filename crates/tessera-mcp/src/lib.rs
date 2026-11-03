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
//! of arguments (Design Law 6) — unless the owner has let this agent into
//! that vault and it is unlocked, and then only through the read tools
//! (spec §9.1).
//!
//! The protocol is transport-free: [`dispatch`] takes a JSON-RPC message and
//! returns one. [`McpServer`] frames it over stdio for local harnesses; the
//! daemon serves the same function over streamable HTTP for networked ones
//! (spec §8) — one permission engine, one audit log, two pipes.
#![forbid(unsafe_code)]

pub mod edit;
pub mod peers;
pub mod present;
pub mod protocol;
pub mod resources;
pub mod tools;

use tessera_core::{
    AlbumStore, AppearanceStore, BrainStore, CaptionStore, FaceStore, OcrStore, PhotoStore,
    PolicyStore, SuggestStore, TagStore, VaultStore, VectorStore,
};

pub use edit::{Committed, Draft, Editor, NoEditor};
pub use peers::{Federation, NoPeers};
pub use present::{NoScreen, Presenter, View};
pub use protocol::{dispatch, McpServer, PROTOCOL_VERSION};
pub use tools::{catalog, category};

/// One agent's connection to the library: what it can reach, who it is, and
/// the screen it may drive.
///
/// Everything a tool is allowed to touch arrives through here, so adding a
/// capability (a screen, and next an editor) is a field rather than another
/// parameter threaded through every call site.
pub struct Connection<'a, S> {
    store: &'a S,
    agent: &'a str,
    screen: &'a dyn Presenter,
    editor: &'a dyn Editor,
    peers: &'a dyn Federation,
}

/// The presenter used when no screen is attached (the stdio transport).
static NO_SCREEN: NoScreen = NoScreen;

/// The editor used when no editing surface is attached.
static NO_EDITOR: NoEditor = NoEditor;

/// The way out used when no hub is running.
static NO_PEERS: NoPeers = NoPeers;

impl<'a, S: Library> Connection<'a, S> {
    /// A headless connection: tools return data, nothing is displayed.
    pub fn new(store: &'a S, agent: &'a str) -> Self {
        Self {
            store,
            agent,
            screen: &NO_SCREEN,
            editor: &NO_EDITOR,
            peers: &NO_PEERS,
        }
    }

    /// Attach a screen for the presentation tools (spec §8.3) to drive.
    pub fn with_screen(mut self, screen: &'a dyn Presenter) -> Self {
        self.screen = screen;
        self
    }

    /// Attach an editing surface so drafts can be composed and committed.
    pub fn with_editor(mut self, editor: &'a dyn Editor) -> Self {
        self.editor = editor;
        self
    }

    /// Attach the hub, so the peer tools can ask other hubs.
    pub fn with_peers(mut self, peers: &'a dyn Federation) -> Self {
        self.peers = peers;
        self
    }

    /// The way out to other hubs, which refuses when there is none.
    pub fn peers(&self) -> &dyn Federation {
        self.peers
    }

    /// The editing surface, which refuses everything when none is attached.
    pub fn editor(&self) -> &dyn Editor {
        self.editor
    }

    /// The library this agent is connected to.
    pub fn store(&self) -> &S {
        self.store
    }

    /// The agent's identity, which keys grants and the audit log.
    pub fn agent(&self) -> &str {
        self.agent
    }

    /// Show a view, returning whether a screen took it.
    pub fn present(&self, view: &View) -> bool {
        self.screen.present(view)
    }
}

impl<S> std::fmt::Debug for Connection<'_, S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("agent", &self.agent)
            .finish_non_exhaustive()
    }
}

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
    + VaultStore
    + SuggestStore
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
        + VaultStore
        + SuggestStore
{
}
