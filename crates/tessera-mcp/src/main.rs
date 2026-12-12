//! The Tessera MCP server binary (stdio transport).
//!
//! Usage: `tessera-mcp [db-path] [--agent NAME]`. The defaults are the
//! library the daemon uses (`$TESSERA_DATA`, else `~/.local/share/tessera`)
//! and agent `default`. Point an agent harness's MCP config at this binary and it
//! speaks newline-delimited JSON-RPC over stdin/stdout. The agent name keys
//! the permission engine and the audit log (spec §8), so give each connected
//! harness its own name.

use tessera_mcp::McpServer;
use tessera_store::SqliteStore;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut db = tessera_core::config::default_data_dir()
        .join("tessera.db")
        .to_string_lossy()
        .into_owned();
    let mut agent = "default".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--agent" {
            agent = args.next().ok_or("--agent requires a name")?;
        } else {
            db = arg;
        }
    }

    if let Some(dir) = std::path::Path::new(&db).parent() {
        if dir == tessera_core::config::default_data_dir() {
            tessera_core::config::create_private_dir(dir)?;
        } else {
            std::fs::create_dir_all(dir)?;
        }
    }
    // The same library key the daemon opens it with, from the keychain;
    // a locked library is unlocked in the app, where its owner types its
    // recovery words, never through an agent.
    let keys = tessera_store::keychain::configured_library();
    let store: SqliteStore =
        match tessera_store::open_library(std::path::Path::new(&db), keys.as_ref())? {
            tessera_store::Opened::Open { store, note } => {
                if let Some(note) = note {
                    eprintln!("  {note}");
                }
                store
            }
            tessera_store::Opened::Locked { why } => {
                return Err(format!(
                    "the library is locked ({why}): open Tessera and type its recovery words"
                )
                .into())
            }
        };
    // Logs go to stderr: stdout is the protocol channel.
    eprintln!("tessera-mcp serving over stdio (db: {db}, agent: {agent})");
    McpServer::with_agent(store, agent).serve(std::io::stdin().lock(), std::io::stdout().lock())?;
    Ok(())
}
