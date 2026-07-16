//! The Tessera MCP server binary (stdio transport).
//!
//! Usage: `tessera-mcp [db-path] [--agent NAME]` — default `tessera.db` and
//! agent `default`. Point an agent harness's MCP config at this binary and it
//! speaks newline-delimited JSON-RPC over stdin/stdout. The agent name keys
//! the permission engine and the audit log (spec §8), so give each connected
//! harness its own name.

use tessera_mcp::McpServer;
use tessera_store::SqliteStore;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut db = "tessera.db".to_string();
    let mut agent = "default".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--agent" {
            agent = args.next().ok_or("--agent requires a name")?;
        } else {
            db = arg;
        }
    }

    let store = SqliteStore::open(&db)?;
    // Logs go to stderr: stdout is the protocol channel.
    eprintln!("tessera-mcp serving over stdio (db: {db}, agent: {agent})");
    McpServer::with_agent(store, agent).serve(std::io::stdin().lock(), std::io::stdout().lock())?;
    Ok(())
}
