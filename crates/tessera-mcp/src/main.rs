//! The Tessera MCP server binary (stdio transport).
//!
//! Usage: `tessera-mcp [db-path]` — default `tessera.db`, matching the
//! daemon. Point an agent harness's MCP config at this binary and it speaks
//! newline-delimited JSON-RPC over stdin/stdout.

use tessera_mcp::McpServer;
use tessera_store::SqliteStore;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "tessera.db".to_string());
    let store = SqliteStore::open(&db)?;
    // Logs go to stderr: stdout is the protocol channel.
    eprintln!("tessera-mcp serving over stdio (db: {db})");
    McpServer::new(store).serve(std::io::stdin().lock(), std::io::stdout().lock())?;
    Ok(())
}
