//! Opening the library: encrypted under the library key (see
//! `library_key`), with the key from the keychain — or, when the keychain
//! does not have it, from the owner's recovery words.
//!
//! - **A new library** is made encrypted, under a new key the keychain
//!   keeps.
//! - **A library from before** is encrypted the first time it opens: copied
//!   into an encrypted database, the copy checked table by table against
//!   the original, and only then the original overwritten and removed. A
//!   copy interrupted part-way is thrown away and made again; one that was
//!   finished is put in place. Nothing is ever left half-done.
//! - **An encrypted library whose key is not here** — restored from a
//!   backup, moved from another computer, or a keychain that lost it — is
//!   *locked*: it opens with its recovery words, and the keychain keeps the
//!   key from then on.
//!
//! The key is never the only copy of itself the owner has not seen: when
//! the keychain cannot keep it, the library stays unencrypted — and says
//! so — rather than being locked under a key nobody wrote down. It is
//! encrypted at the first start where the keychain can.
//!
//! Which key the keychain holds for this library is named by a random id
//! in `<database>.keyid` beside the database: it says nothing about the
//! library, and travels with the folder, so a library restored where it
//! was opens without the words.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use tessera_core::{Error, Result};

use crate::keychain::Keyring;
use crate::library_key::LibrarySecret;
use crate::SqliteStore;

/// What opening the library came to. Made once per start, so its size
/// does not matter.
#[allow(clippy::large_enum_variant)]
pub enum Opened {
    /// Open. `note`, when there is one, is for the owner: it was just
    /// encrypted, or why it could not be.
    Open {
        store: SqliteStore,
        note: Option<String>,
    },
    /// Encrypted, and its key is not here: its recovery words open it.
    Locked { why: String },
}

/// What a database file is.
#[derive(PartialEq, Eq, Debug)]
enum Kind {
    /// No database yet.
    New,
    /// An unencrypted SQLite database.
    Plain,
    /// Anything else: encrypted.
    Encrypted,
}

const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

fn kind(path: &Path) -> Result<Kind> {
    use std::io::Read;
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Kind::New),
        Err(e) => return Err(e.into()),
    };
    let mut header = [0u8; 16];
    let mut read = 0;
    while read < header.len() {
        match file.read(&mut header[read..])? {
            0 => break,
            n => read += n,
        }
    }
    Ok(match read {
        0 => Kind::New,
        16 if &header == SQLITE_HEADER => Kind::Plain,
        _ => Kind::Encrypted,
    })
}

/// `path` with `suffix` on the end of its name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The name the keychain keeps this library's key under.
fn key_id(path: &Path) -> Result<String> {
    let file = beside(path, ".keyid");
    if let Ok(id) = std::fs::read_to_string(&file) {
        let id = id.trim();
        if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(id.to_string());
        }
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error::InvalidData(e.to_string()))?;
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    crate::keychain::write_private(&file, format!("{id}\n").as_bytes())
        .map_err(Error::InvalidData)?;
    Ok(id)
}

/// Overwrite a file and remove it — for what that is worth on the file
/// system it is on: a copy-on-write or flash-translated disk may keep the
/// old blocks, which is why everything written from now on is encrypted.
fn shred(path: &Path) -> Result<()> {
    use std::io::Write;
    let len = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    {
        let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
        let zeros = vec![0u8; 1 << 20];
        let mut left = len;
        while left > 0 {
            let n = left.min(zeros.len() as u64) as usize;
            file.write_all(&zeros[..n])?;
            left -= n as u64;
        }
        file.sync_all()?;
    }
    std::fs::remove_file(path)?;
    Ok(())
}

/// Shred a database and its companion files.
fn shred_database(path: &Path) -> Result<()> {
    for suffix in ["-wal", "-shm", "-journal", ""] {
        shred(&beside(path, suffix))?;
    }
    Ok(())
}

/// Finish what an interrupted encryption left: a finished copy is put in
/// place of the original; an unfinished one is thrown away.
fn finish_interrupted(path: &Path) -> Result<()> {
    let ready = beside(path, ".encrypted");
    let partial = beside(path, ".encrypting");
    if ready.exists() {
        // Checked against the original before it was named so: whatever
        // is left of the original goes.
        shred_database(path)?;
        std::fs::rename(&ready, path)?;
    }
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let file = beside(&partial, suffix);
        if file.exists() {
            std::fs::remove_file(file)?;
        }
    }
    Ok(())
}

/// Every table, and how many rows it holds. A full-text index is counted
/// by the tables it keeps its content in.
fn census(conn: &Connection, schema: &str) -> Result<Vec<(String, i64)>> {
    let mut tables: Vec<String> = conn
        .prepare(&format!(
            "SELECT name FROM {schema}.sqlite_master WHERE type = 'table' \
             AND name NOT LIKE 'sqlite_%' AND sql NOT LIKE 'CREATE VIRTUAL TABLE%' \
             ORDER BY name"
        ))
        .and_then(|mut s| {
            s.query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(Error::storage)?;
    tables.sort();
    let mut out = Vec::with_capacity(tables.len());
    for t in tables {
        let n: i64 = conn
            .query_row(
                &format!(
                    "SELECT count(*) FROM {schema}.\"{}\"",
                    t.replace('"', "\"\"")
                ),
                [],
                |r| r.get(0),
            )
            .map_err(Error::storage)?;
        out.push((t, n));
    }
    Ok(out)
}

/// Encrypt an unencrypted library in place, under `secret`.
fn encrypt(path: &Path, secret: &LibrarySecret) -> Result<()> {
    let partial = beside(path, ".encrypting");
    let ready = beside(path, ".encrypted");
    {
        let conn = Connection::open(path).map_err(Error::storage)?;
        // Everything in the log into the file, so the copy has all of it.
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .map_err(Error::storage)?;
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(Error::storage)?;
        crate::sqlite::private::create(&partial)?;
        let attach = zeroize::Zeroizing::new(format!(
            "ATTACH DATABASE ?1 AS encrypted KEY \"{}\"",
            secret.database_key().as_str()
        ));
        conn.execute(&attach, [partial.to_string_lossy()])
            .map_err(Error::storage)?;
        conn.query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(()))
            .map_err(Error::storage)?;
        // The export copies tables, not the schema's version.
        conn.execute_batch(&format!("PRAGMA encrypted.user_version = {version};"))
            .map_err(Error::storage)?;
        let before = census(&conn, "main")?;
        let after = census(&conn, "encrypted")?;
        conn.execute_batch("DETACH DATABASE encrypted;")
            .map_err(Error::storage)?;
        if before != after {
            return Err(Error::InvalidData(
                "the encrypted copy of the library did not match it; the library is unchanged"
                    .into(),
            ));
        }
    }
    // Checked again through a connection of its own, as the library will
    // open it.
    match SqliteStore::open_encrypted(&partial, secret.clone())? {
        Some(store) => drop(store),
        None => {
            return Err(Error::InvalidData(
                "the encrypted copy of the library did not open; the library is unchanged".into(),
            ))
        }
    }
    for suffix in ["-wal", "-shm"] {
        let file = beside(&partial, suffix);
        if file.exists() {
            std::fs::remove_file(file)?;
        }
    }
    std::fs::rename(&partial, &ready)?;
    finish_interrupted(path)
}

/// Open the library at `path` (see the module docs).
pub fn open_library(path: &Path, keys: &dyn Keyring) -> Result<Opened> {
    finish_interrupted(path)?;
    let id = key_id(path)?;
    let place = keys.place();
    match kind(path)? {
        kind @ (Kind::New | Kind::Plain) => {
            // A key the keychain already holds for this library — from an
            // encryption that stopped part-way — else a new one.
            let secret = match keys.load_library(&id) {
                Ok(Some(secret)) => secret,
                Ok(None) => LibrarySecret::generate()?,
                Err(e) => return unencrypted(path, &place, &e),
            };
            if let Err(e) = keys.keep_library(&id, &secret) {
                return unencrypted(path, &place, &e);
            }
            let note = if kind == Kind::Plain {
                encrypt(path, &secret)?;
                Some(format!(
                    "the library is encrypted now, under a key kept in {place}; \
                     write down its recovery words (Security, in the app)"
                ))
            } else {
                None
            };
            let store = SqliteStore::open_encrypted(path, secret)?.ok_or_else(|| {
                Error::InvalidData("the library's new key did not open it".into())
            })?;
            Ok(Opened::Open { store, note })
        }
        Kind::Encrypted => match keys.load_library(&id) {
            Ok(Some(secret)) => match SqliteStore::open_encrypted(path, secret)? {
                Some(store) => Ok(Opened::Open { store, note: None }),
                None => Ok(Opened::Locked {
                    why: format!("the key {place} holds for it does not open it"),
                }),
            },
            Ok(None) => Ok(Opened::Locked {
                why: format!(
                    "its key is not in {place} — a library restored from a backup, moved \
                     here, or a keychain that lost it"
                ),
            }),
            Err(e) => Ok(Opened::Locked {
                why: format!("{place} could not be read ({e})"),
            }),
        },
    }
}

fn unencrypted(path: &Path, place: &str, why: &str) -> Result<Opened> {
    Ok(Opened::Open {
        store: SqliteStore::open(path)?,
        note: Some(format!(
            "the library is NOT encrypted: {place} could not keep its key ({why}). It will \
             be encrypted at the first start where it can"
        )),
    })
}

/// Open a locked library with its recovery words, and have the keychain
/// keep its key from now on. `note`: why the keychain could not, when it
/// could not — the words will be asked for again at the next start.
pub fn unlock_library(
    path: &Path,
    words: &str,
    keys: &dyn Keyring,
) -> Result<(SqliteStore, Option<String>)> {
    let secret = LibrarySecret::from_words(words)?;
    let store = SqliteStore::open_encrypted(path, secret.clone())?.ok_or_else(|| {
        Error::InvalidData(
            "those are recovery words, but not this library's — another library's, perhaps".into(),
        )
    })?;
    let id = key_id(path)?;
    let note = keys.keep_library(&id, &secret).err().map(|e| {
        format!(
            "{} could not keep the library key ({e}); its recovery words will be asked for \
             again at the next start",
            keys.place()
        )
    });
    Ok((store, note))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::MemoryKeyring;
    use tessera_core::{ContentHash, NewPhoto, PhotoStore};

    fn photo(n: u8) -> NewPhoto {
        NewPhoto::new(
            ContentHash::from_bytes([n; 32]),
            format!("/lib/secret-{n}.jpg"),
            "image/jpeg",
        )
    }

    fn open(path: &Path, keys: &MemoryKeyring) -> Opened {
        open_library(path, keys).unwrap()
    }

    fn bytes_of(path: &Path) -> Vec<u8> {
        let mut all = Vec::new();
        for suffix in ["", "-wal"] {
            if let Ok(b) = std::fs::read(beside(path, suffix)) {
                all.extend(b);
            }
        }
        all
    }

    #[test]
    fn a_new_library_is_encrypted_and_its_words_open_every_backup() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("t.db");
        let keys = MemoryKeyring::default();
        let Opened::Open { store, note } = open(&db, &keys) else {
            panic!("open");
        };
        assert!(note.is_none());
        assert!(store.encrypted());
        store.insert_photo(&photo(1)).unwrap();
        let words = store.recovery_words().unwrap().to_string();
        store.checkpoint().unwrap();
        drop(store);
        assert!(!bytes_of(&db).windows(10).any(|w| w == b"secret-1.j"));
        assert_eq!(kind(&db).unwrap(), Kind::Encrypted);

        // A backup, taken now — the database alone, no key id beside it.
        let backup = dir.path().join("backup.db");
        std::fs::copy(&db, &backup).unwrap();

        // Opened again: the keychain has the key.
        let Opened::Open { store, .. } = open(&db, &keys) else {
            panic!("reopen");
        };
        store.insert_photo(&photo(2)).unwrap();
        drop(store);

        // The backup, restored on a computer whose keychain never had it:
        // locked, and the words open it.
        let elsewhere = MemoryKeyring::default();
        assert!(matches!(open(&backup, &elsewhere), Opened::Locked { .. }));
        let wrong = LibrarySecret::generate().unwrap().words();
        assert!(unlock_library(&backup, &wrong, &elsewhere).is_err());
        assert!(unlock_library(&backup, "harbor violin", &elsewhere).is_err());
        let (store, note) = unlock_library(&backup, &words, &elsewhere).unwrap();
        assert!(note.is_none());
        assert_eq!(store.count().unwrap(), 1, "as it was when backed up");
        drop(store);
        // And kept: the next start opens it without them.
        assert!(matches!(open(&backup, &elsewhere), Opened::Open { .. }));

        // The keychain here lost it: the same words, the newer library.
        keys.clear();
        assert!(matches!(open(&db, &keys), Opened::Locked { .. }));
        let (store, _) = unlock_library(&db, &words, &keys).unwrap();
        assert_eq!(store.count().unwrap(), 2);
    }

    #[test]
    fn a_library_from_before_is_encrypted_whole_and_its_old_file_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("t.db");
        {
            let plain = SqliteStore::open(&db).unwrap();
            for n in 1..=5 {
                plain.insert_photo(&photo(n)).unwrap();
            }
        }
        assert_eq!(kind(&db).unwrap(), Kind::Plain);
        assert!(bytes_of(&db).windows(10).any(|w| w == b"secret-3.j"));

        let keys = MemoryKeyring::default();
        let Opened::Open { store, note } = open(&db, &keys) else {
            panic!("open");
        };
        assert!(note.unwrap().contains("encrypted now"));
        assert_eq!(store.count().unwrap(), 5);
        // Search came across too.
        let hits = store.search("secret", 10).unwrap();
        assert_eq!(hits.len(), 5, "full-text search over the encrypted copy");
        // The schema's version came across: no migration ran twice.
        store.insert_photo(&photo(6)).unwrap();
        drop(store);
        assert_eq!(kind(&db).unwrap(), Kind::Encrypted);
        assert!(!bytes_of(&db).windows(10).any(|w| w == b"secret-3.j"));
        for left in [".encrypting", ".encrypted"] {
            assert!(!beside(&db, left).exists());
        }
    }

    #[test]
    fn with_no_keychain_it_stays_unencrypted_rather_than_lock_out_its_owner() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("t.db");
        let keys = MemoryKeyring::default();
        keys.unavailable
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let Opened::Open { store, note } = open(&db, &keys) else {
            panic!("open");
        };
        assert!(!store.encrypted());
        assert!(note.unwrap().contains("NOT encrypted"));
        store.insert_photo(&photo(1)).unwrap();
        drop(store);
        // A start where the keychain works: encrypted then.
        keys.unavailable
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let Opened::Open { store, .. } = open(&db, &keys) else {
            panic!("open");
        };
        assert!(store.encrypted());
        assert_eq!(store.count().unwrap(), 1);
    }

    #[test]
    fn an_encryption_cut_short_is_finished_or_started_again() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("t.db");
        {
            let plain = SqliteStore::open(&db).unwrap();
            plain.insert_photo(&photo(1)).unwrap();
        }
        // Cut short part-way through the copy: thrown away, done again.
        std::fs::write(beside(&db, ".encrypting"), b"half a copy").unwrap();
        let keys = MemoryKeyring::default();
        let Opened::Open { store, .. } = open(&db, &keys) else {
            panic!("open");
        };
        assert_eq!(store.count().unwrap(), 1);
        drop(store);
        assert!(!beside(&db, ".encrypting").exists());

        // Cut short after the copy was checked but before it was put in
        // place: put in place.
        std::fs::rename(&db, beside(&db, ".encrypted")).unwrap();
        std::fs::write(&db, b"what was left of the original").unwrap();
        let Opened::Open { store, .. } = open(&db, &keys) else {
            panic!("open");
        };
        assert_eq!(store.count().unwrap(), 1);
    }
}
