//! Vaults: what the lock decides, and what survives a restart.

use tessera_core::{ContentHash, NewPhoto, PhotoStore, VaultContents, VaultStore};
use tessera_store::SqliteStore;

fn photo(seed: u8, path: &str) -> NewPhoto {
    NewPhoto::new(ContentHash::from_bytes([seed; 32]), path, "image/jpeg")
}

/// A database file of its own, because the thing under test is what happens
/// when the process that opened it goes away. `tessera-store` has no
/// dev-dependencies and this is not worth the first one.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tessera-vault-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn db(&self) -> std::path::PathBuf {
        self.0.join("t.db")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_vault_re_seals_itself_across_a_restart_unless_told_not_to() {
    let scratch = Scratch::new("restart");
    let db = scratch.db();

    let (careful, casual, a, b) = {
        let store = SqliteStore::open(&db).unwrap();
        let careful = store.create_vault("Paperwork").unwrap();
        let casual = store.create_vault("Keepsakes").unwrap();
        let a = store.insert_photo(&photo(1, "/lib/a.jpg")).unwrap();
        let b = store.insert_photo(&photo(2, "/lib/b.jpg")).unwrap();
        store.put_in_vault(a, Some(careful)).unwrap();
        store.put_in_vault(b, Some(casual)).unwrap();

        // One vault is told to stay as it is left; the other is not.
        store.set_relock_on_restart(casual, false).unwrap();
        store.unlock_vault(careful).unwrap();
        store.unlock_vault(casual).unwrap();
        assert_eq!(store.count_active().unwrap(), 2, "both open");
        (careful, casual, a, b)
    };

    // The daemon comes back.
    let store = SqliteStore::open(&db).unwrap();
    assert!(
        !store.get_vault(careful).unwrap().unwrap().unlocked,
        "a vault that re-seals itself always starts sealed"
    );
    assert!(
        store.get_vault(casual).unwrap().unwrap().unlocked,
        "a vault the owner deliberately left open comes back open"
    );
    assert_eq!(store.unlocked_vaults().unwrap(), vec![casual]);

    // And that is what the library shows: one photo out of sight, one not.
    assert_eq!(store.count_active().unwrap(), 1);
    assert!(store.get_visible_photo(a).unwrap().is_none());
    assert!(store.get_visible_photo(b).unwrap().is_some());

    // Turning re-locking back on does not resurrect a stale "left open".
    store.set_relock_on_restart(casual, true).unwrap();
    let store = SqliteStore::open(&db).unwrap();
    assert!(!store.get_vault(casual).unwrap().unwrap().unlocked);
    assert_eq!(store.count_active().unwrap(), 0);
}

#[test]
fn deleting_a_vault_does_what_it_was_told_and_nothing_else() {
    let store = SqliteStore::open_in_memory().unwrap();
    let one = store.create_vault("One").unwrap();
    let two = store.create_vault("Two").unwrap();
    let a = store.insert_photo(&photo(1, "/lib/a.jpg")).unwrap();
    let b = store.insert_photo(&photo(2, "/lib/b.jpg")).unwrap();
    let c = store.insert_photo(&photo(3, "/lib/c.jpg")).unwrap();
    for p in [a, b] {
        store.put_in_vault(p, Some(one)).unwrap();
    }

    // Moving: still away, somewhere else.
    assert_eq!(
        store
            .delete_vault(one, VaultContents::MoveTo { vault: two })
            .unwrap(),
        2
    );
    assert_eq!(store.vault_photo_count(two).unwrap(), 2);
    assert_eq!(store.count_active().unwrap(), 1, "only the loose photo");
    assert!(store.get_vault(one).unwrap().is_none());

    // Releasing: back in the library, visible.
    assert_eq!(store.delete_vault(two, VaultContents::Release).unwrap(), 2);
    assert_eq!(store.count_active().unwrap(), 3);

    // Forgetting: the rows go, and nothing else does.
    let three = store.create_vault("Three").unwrap();
    store.put_in_vault(c, Some(three)).unwrap();
    assert_eq!(store.delete_vault(three, VaultContents::Forget).unwrap(), 1);
    assert!(store.get_photo(c).unwrap().is_none());
    assert_eq!(store.count_active().unwrap(), 2);

    // A vault cannot be poured into itself, and a photo cannot be put into a
    // vault that is not there.
    let four = store.create_vault("Four").unwrap();
    assert!(store
        .delete_vault(four, VaultContents::MoveTo { vault: four })
        .is_err());
    assert!(store
        .put_in_vault(a, Some(tessera_core::VaultId(999)))
        .is_err());
}
