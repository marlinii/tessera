//! SQLite implementation of [`PhoneStore`]: the owner's paired phones, and
//! what they have sent.

use rusqlite::{params, OptionalExtension, Row};
use tessera_core::{ContentHash, Error, Phone, PhoneId, PhoneStore, Result, Timestamp};

use crate::sqlite::SqliteStore;

const PHONE_COLUMNS: &str =
    "id, endpoint, name, model, folder, paired_at, last_seen, photos, bytes";

fn map_phone(r: &Row<'_>) -> rusqlite::Result<Phone> {
    Ok(Phone {
        id: PhoneId(r.get(0)?),
        endpoint: r.get(1)?,
        name: r.get(2)?,
        model: r.get(3)?,
        folder: r.get(4)?,
        paired_at: Timestamp(r.get(5)?),
        last_seen: r.get::<_, Option<i64>>(6)?.map(Timestamp),
        photos: r.get(7)?,
        bytes: r.get(8)?,
    })
}

/// A name as kept: trimmed, short, never empty.
fn tidy(name: &str, otherwise: &str) -> String {
    let name: String = name.trim().chars().take(80).collect();
    if name.is_empty() {
        otherwise.to_string()
    } else {
        name
    }
}

impl PhoneStore for SqliteStore {
    fn pair_phone(&self, endpoint: &str, name: &str, model: &str, folder: &str) -> Result<Phone> {
        let name = tidy(name, "Phone");
        let model = tidy(model, "");
        let conn = self.lock();
        conn.query_row(
            &format!(
                "INSERT INTO phone (endpoint, name, model, folder, paired_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (endpoint) DO UPDATE SET
                   name = excluded.name, model = excluded.model
                 RETURNING {PHONE_COLUMNS}"
            ),
            params![endpoint, name, model, folder, Timestamp::now().0],
            map_phone,
        )
        .map_err(Error::storage)
    }

    fn phone_by_endpoint(&self, endpoint: &str) -> Result<Option<Phone>> {
        let conn = self.lock();
        conn.query_row(
            &format!("SELECT {PHONE_COLUMNS} FROM phone WHERE endpoint = ?1"),
            [endpoint],
            map_phone,
        )
        .optional()
        .map_err(Error::storage)
    }

    fn get_phone(&self, id: PhoneId) -> Result<Option<Phone>> {
        let conn = self.lock();
        conn.query_row(
            &format!("SELECT {PHONE_COLUMNS} FROM phone WHERE id = ?1"),
            [id.0],
            map_phone,
        )
        .optional()
        .map_err(Error::storage)
    }

    fn phones(&self) -> Result<Vec<Phone>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PHONE_COLUMNS} FROM phone
                 ORDER BY coalesce(last_seen, paired_at) DESC, id DESC"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], map_phone)
            .map_err(Error::storage)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Error::storage);
        rows
    }

    fn unpair_phone(&self, id: PhoneId) -> Result<bool> {
        let conn = self.lock();
        conn.execute("DELETE FROM phone WHERE id = ?1", [id.0])
            .map(|n| n > 0)
            .map_err(Error::storage)
    }

    fn phone_seen(&self, id: PhoneId, name: &str, model: &str) -> Result<()> {
        let name = tidy(name, "Phone");
        let model = tidy(model, "");
        let conn = self.lock();
        conn.execute(
            "UPDATE phone SET last_seen = ?2, name = ?3,
               model = CASE WHEN ?4 = '' THEN model ELSE ?4 END
             WHERE id = ?1",
            params![id.0, Timestamp::now().0, name, model],
        )
        .map(|_| ())
        .map_err(Error::storage)
    }

    fn phone_sent(&self, id: PhoneId, hash: &ContentHash, bytes: u64) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let new = tx
            .execute(
                "INSERT INTO phone_sent (content_hash, phone_id, sent_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (content_hash) DO NOTHING",
                params![hash.as_slice(), id.0, Timestamp::now().0],
            )
            .map_err(Error::storage)?;
        if new > 0 {
            tx.execute(
                "UPDATE phone SET photos = photos + 1, bytes = bytes + ?2 WHERE id = ?1",
                params![id.0, i64::try_from(bytes).unwrap_or(i64::MAX)],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)
    }

    fn has_content(&self, hashes: &[ContentHash]) -> Result<Vec<bool>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM photo WHERE content_hash = ?1)
                     OR EXISTS (SELECT 1 FROM phone_sent WHERE content_hash = ?1)",
            )
            .map_err(Error::storage)?;
        hashes
            .iter()
            .map(|h| {
                stmt.query_row([h.as_slice()], |r| r.get::<_, bool>(0))
                    .map_err(Error::storage)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_core::{NewPhoto, PhotoStore};

    fn hash(n: u8) -> ContentHash {
        ContentHash::from_bytes([n; 32])
    }

    #[test]
    fn a_phone_is_paired_once_and_keeps_its_folder() {
        let store = SqliteStore::open_in_memory().unwrap();
        let first = store
            .pair_phone("key-a", "  Pixel 9 ", "Google Pixel 9", "pixel-9-aaaaaa")
            .unwrap();
        assert_eq!(first.name, "Pixel 9");
        let again = store
            .pair_phone("key-a", "Work phone", "Google Pixel 9", "work-phone-aaaaaa")
            .unwrap();
        assert_eq!(again.id, first.id);
        assert_eq!(again.name, "Work phone");
        assert_eq!(again.folder, "pixel-9-aaaaaa", "the folder never moves");
        assert_eq!(store.phones().unwrap().len(), 1);
        assert!(store.phone_by_endpoint("key-b").unwrap().is_none());
    }

    #[test]
    fn what_a_phone_sent_is_known_even_after_it_is_gone() {
        let store = SqliteStore::open_in_memory().unwrap();
        let phone = store.pair_phone("key-a", "Pixel", "", "pixel").unwrap();
        store
            .insert_photo(&NewPhoto::new(hash(1), "/p/a.jpg", "image/jpeg"))
            .unwrap();
        store.phone_sent(phone.id, &hash(2), 1000).unwrap();
        store.phone_sent(phone.id, &hash(2), 1000).unwrap();
        assert_eq!(
            store.has_content(&[hash(1), hash(2), hash(3)]).unwrap(),
            vec![true, true, false]
        );
        let seen = store.get_phone(phone.id).unwrap().unwrap();
        assert_eq!((seen.photos, seen.bytes), (1, 1000), "counted once");

        store.phone_seen(phone.id, "Pixel 9", "").unwrap();
        let seen = store.get_phone(phone.id).unwrap().unwrap();
        assert!(seen.last_seen.is_some());
        assert_eq!(seen.name, "Pixel 9");

        assert!(store.unpair_phone(phone.id).unwrap());
        assert!(!store.unpair_phone(phone.id).unwrap());
        assert_eq!(store.has_content(&[hash(2)]).unwrap(), vec![true]);
    }
}
