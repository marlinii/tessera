//! Scan a folder into a Tessera library and print what was ingested.
//!
//! Usage: `cargo run -p tessera-index --example scan -- <dir> [db-path]`
//! With no db-path an in-memory library is used (results printed, then discarded).

use tessera_core::PhotoStore;
use tessera_index::Indexer;
use tessera_store::SqliteStore;

fn main() -> tessera_core::Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next() else {
        eprintln!("usage: scan <dir> [db-path]");
        std::process::exit(2);
    };

    let store = match args.next() {
        Some(db) => SqliteStore::open(db)?,
        None => SqliteStore::open_in_memory()?,
    };

    let stats = Indexer::new(&store).scan(&dir)?;
    println!(
        "scanned {dir}: imported={} skipped(dupe)={} failed={}",
        stats.imported, stats.skipped, stats.failed
    );
    println!("library now holds {} photo(s)", store.count()?);
    Ok(())
}
