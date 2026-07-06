//! The Tessera daemon binary.
//!
//! Usage: `tessera-server [db-path] [listen-addr]`
//! Defaults: `tessera.db` and `127.0.0.1:4321`.

use std::sync::Arc;

use tessera_server::{app, AppState, ThumbnailCache};
use tessera_store::SqliteStore;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let db = args.next().unwrap_or_else(|| "tessera.db".to_string());
    let addr = args.next().unwrap_or_else(|| "127.0.0.1:4321".to_string());

    let store = Arc::new(SqliteStore::open(&db)?);
    let thumb_dir = std::path::Path::new(&db)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("tessera-thumbnails");
    let state = AppState::new(store, ThumbnailCache::new(thumb_dir, 384));

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    eprintln!("tessera-server listening on http://{addr}  (db: {db})");
    axum::serve(listener, app(state).into_make_service()).await?;
    Ok(())
}
