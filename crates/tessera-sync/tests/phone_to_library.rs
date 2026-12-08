//! A phone and its library, each a real iroh endpoint on this machine:
//! paired by invite, asked what is new, sent byte for byte, resumed after a
//! cut-off — and sealed in an encrypted library.

use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use iroh::protocol::Router;
use iroh::SecretKey;
use tessera_core::{sealed, ContentHash, Phone, PhoneStore, PhotoStore};
use tessera_index::{Indexer, Outcome};
use tessera_store::{LibrarySecret, SqliteStore};
use tessera_sync::{
    hash_reader, Desk, Have, Intake, Network, PhoneLink, SyncError, Taken, ALPN, CHUNK,
};

/// The library taking in what its phones send, as the server does.
struct Library(Arc<SqliteStore>);

impl Intake for Library {
    fn take_in(&self, _phone: &Phone, path: &Path) -> Result<Taken, String> {
        match Indexer::new(self.0.as_ref()).ingest_file(path) {
            Ok(Outcome::Imported(id) | Outcome::Unreadable(id) | Outcome::Moved(id)) => {
                Ok(Taken::Photo(id.0))
            }
            Ok(Outcome::SkippedDuplicate) => Ok(Taken::Had),
            Err(e) => Err(e.to_string()),
        }
    }
}

struct Hub {
    store: Arc<SqliteStore>,
    desk: Arc<Desk<SqliteStore, Library>>,
    router: Router,
    root: PathBuf,
    _dir: tempfile::TempDir,
}

async fn hub(encrypted: bool) -> Hub {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(if encrypted {
        SqliteStore::open_encrypted(
            dir.path().join("library.db"),
            LibrarySecret::generate().unwrap(),
        )
        .unwrap()
        .unwrap()
    } else {
        SqliteStore::open(dir.path().join("library.db")).unwrap()
    });
    let root = dir.path().join("phones");
    if let Some(key) = store.file_key() {
        sealed::seal_folder(&root, Arc::new(key));
    }
    let desk = Desk::new(
        store.clone(),
        Library(store.clone()),
        root.clone(),
        "Home library",
    );
    let endpoint = tessera_relay::bind(SecretKey::generate(), Network::Loopback)
        .await
        .unwrap();
    let router = Router::builder(endpoint)
        .accept(ALPN, desk.handler())
        .spawn();
    Hub {
        store,
        desk,
        router,
        root,
        _dir: dir,
    }
}

impl Hub {
    fn invite(&self) -> String {
        self.desk
            .invite(self.router.endpoint().addr(), None, Duration::from_secs(60))
            .unwrap()
    }
}

async fn phone() -> PhoneLink {
    PhoneLink::start(SecretKey::generate(), Network::Loopback)
        .await
        .unwrap()
}

fn photo_bytes() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tessera-index/tests/fixtures/exif_sample.jpg"
    ))
    .unwrap()
}

/// A big "photo": several chunks of bytes that are no picture at all — the
/// library keeps it as one it cannot read yet.
fn big_bytes() -> Vec<u8> {
    (0..(CHUNK * 2 + 12_345))
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect()
}

fn hash(bytes: &[u8]) -> ContentHash {
    hash_reader(bytes).unwrap().0
}

/// A file that breaks after `limit` bytes have been read from it — the
/// phone cut off mid-photo.
struct Breaks {
    inner: Cursor<Vec<u8>>,
    limit: u64,
}

impl Read for Breaks {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.inner.position() >= self.limit {
            return Err(std::io::Error::other("the phone went to sleep"));
        }
        self.inner.read(buf)
    }
}

impl Seek for Breaks {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(to)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paired_phone_sends_only_what_is_new_byte_for_byte() {
    let hub = hub(false).await;
    let phone = phone().await;
    let link = phone
        .pair(&hub.invite(), "Pixel 9", "Google Pixel 9")
        .await
        .unwrap();
    assert_eq!(link.name, "Home library");
    assert_eq!(link.id, hub.router.endpoint().id().to_string());
    assert_eq!(
        phone.hello(&link, "Pixel 9", "").await.unwrap(),
        "Home library"
    );

    let paired = hub.store.phones().unwrap();
    assert_eq!(paired.len(), 1);
    assert_eq!(paired[0].endpoint, phone.id());
    assert!(paired[0].last_seen.is_some());

    let bytes = photo_bytes();
    let h = hash(&bytes);
    assert_eq!(phone.have(&link, &[h]).await.unwrap(), vec![Have::No]);

    let mut seen = Vec::new();
    let id = phone
        .put(
            &link,
            &h,
            bytes.len() as u64,
            "DCIM/Camera/PXL_20240501.jpg",
            &mut Cursor::new(bytes.clone()),
            0,
            &mut |n| seen.push(n),
        )
        .await
        .unwrap()
        .expect("a new photo");
    assert_eq!(seen.last(), Some(&(bytes.len() as u64)));

    let photo = hub
        .store
        .get_photo(tessera_core::PhotoId(id))
        .unwrap()
        .unwrap();
    assert_eq!(photo.content_hash, h);
    let kept = Path::new(&photo.file_path);
    assert!(kept.starts_with(hub.root.join(&paired[0].folder)));
    assert_eq!(kept.file_name().unwrap(), "PXL_20240501.jpg");
    assert_eq!(std::fs::read(kept).unwrap(), bytes, "byte for byte");

    // Asked again, the library has it; sent again anyway, it says so.
    assert_eq!(phone.have(&link, &[h]).await.unwrap(), vec![Have::Yes]);
    let again = phone
        .put(
            &link,
            &h,
            bytes.len() as u64,
            "x.jpg",
            &mut Cursor::new(bytes.clone()),
            0,
            &mut |_| {},
        )
        .await
        .unwrap();
    assert_eq!(again, None);

    let counted = hub.store.phones().unwrap().remove(0);
    assert_eq!((counted.photos, counted.bytes), (1, bytes.len() as i64));
    phone.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_photo_cut_off_goes_on_from_where_it_stopped() {
    let hub = hub(false).await;
    let phone = phone().await;
    let link = phone.pair(&hub.invite(), "Pixel", "").await.unwrap();

    let bytes = big_bytes();
    let h = hash(&bytes);
    let size = bytes.len() as u64;
    let cut = phone
        .put(
            &link,
            &h,
            size,
            "VID.jpg",
            &mut Breaks {
                inner: Cursor::new(bytes.clone()),
                limit: CHUNK,
            },
            0,
            &mut |_| {},
        )
        .await;
    assert!(matches!(cut, Err(SyncError::Io(_))), "{cut:?}");

    // The first chunk was kept.
    assert_eq!(
        phone.have(&link, &[h]).await.unwrap(),
        vec![Have::From(CHUNK)]
    );

    // Sending from the start anyway is told where to go on from.
    let mut from = Vec::new();
    let id = phone
        .put(
            &link,
            &h,
            size,
            "VID.jpg",
            &mut Cursor::new(bytes.clone()),
            0,
            &mut |n| from.push(n),
        )
        .await
        .unwrap()
        .expect("taken in");
    assert_eq!(
        from.first(),
        Some(&CHUNK),
        "the kept chunk was not sent twice"
    );
    let photo = hub
        .store
        .get_photo(tessera_core::PhotoId(id))
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read(&photo.file_path).unwrap(), bytes);
    assert!(
        !hub.root
            .join(&hub.store.phones().unwrap()[0].folder)
            .join(".incoming")
            .join(h.to_hex())
            .exists(),
        "nothing left half-sent"
    );
    phone.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invite_works_once_and_a_stranger_is_told_no() {
    let hub = hub(false).await;
    let invite = hub.invite();
    let first = phone().await;
    first.pair(&invite, "Mine", "").await.unwrap();

    let second = phone().await;
    let err = second
        .pair(&invite, "Someone else's", "")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("used or is out of date"), "{err}");

    // Not paired: told so, whatever it asks.
    let link = first.pair(&hub.invite(), "Mine", "").await.unwrap();
    let err = second.hello(&link, "Someone else's", "").await.unwrap_err();
    assert_eq!(err.to_string(), tessera_sync::NOT_PAIRED);
    let bytes = photo_bytes();
    let err = second
        .put(
            &link,
            &hash(&bytes),
            bytes.len() as u64,
            "a.jpg",
            &mut Cursor::new(bytes),
            0,
            &mut |_| {},
        )
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), tessera_sync::NOT_PAIRED);
    assert_eq!(
        hub.store.phones().unwrap().len(),
        1,
        "paired again, still one phone"
    );

    // Unpaired by the owner: told so too.
    let id = hub.store.phones().unwrap()[0].id;
    hub.store.unpair_phone(id).unwrap();
    let err = first.hello(&link, "Mine", "").await.unwrap_err();
    assert_eq!(err.to_string(), tessera_sync::NOT_PAIRED);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_photo_that_does_not_match_its_hash_is_not_kept() {
    let hub = hub(false).await;
    let phone = phone().await;
    let link = phone.pair(&hub.invite(), "Pixel", "").await.unwrap();
    let bytes = photo_bytes();
    let wrong = hash(b"something else");
    let err = phone
        .put(
            &link,
            &wrong,
            bytes.len() as u64,
            "a.jpg",
            &mut Cursor::new(bytes),
            0,
            &mut |_| {},
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("damaged"), "{err}");
    assert_eq!(hub.store.count().unwrap(), 0);
    assert_eq!(hub.store.has_content(&[wrong]).unwrap(), vec![false]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_an_encrypted_library_what_a_phone_sends_is_sealed() {
    let hub = hub(true).await;
    let phone = phone().await;
    let link = phone.pair(&hub.invite(), "Pixel", "").await.unwrap();

    let bytes = big_bytes();
    let h = hash(&bytes);
    let size = bytes.len() as u64;
    // Cut off first, so a chunk waits on disk.
    let _ = phone
        .put(
            &link,
            &h,
            size,
            "PXL_secret_place.jpg",
            &mut Breaks {
                inner: Cursor::new(bytes.clone()),
                limit: CHUNK,
            },
            0,
            &mut |_| {},
        )
        .await;
    let folder = hub.root.join(&hub.store.phones().unwrap()[0].folder);
    let waiting = std::fs::read_dir(folder.join(".incoming").join(h.to_hex()))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(
        sealed::is_sealed(&std::fs::read(&waiting).unwrap()),
        "a waiting chunk is sealed"
    );

    let id = phone
        .put(
            &link,
            &h,
            size,
            "PXL_secret_place.jpg",
            &mut Cursor::new(bytes.clone()),
            0,
            &mut |_| {},
        )
        .await
        .unwrap()
        .unwrap();
    let photo = hub
        .store
        .get_photo(tessera_core::PhotoId(id))
        .unwrap()
        .unwrap();
    let kept = Path::new(&photo.file_path);
    assert!(
        !kept.to_string_lossy().contains("secret"),
        "{}",
        kept.display()
    );
    assert_eq!(kept.extension().unwrap(), "jpg");
    assert!(sealed::is_sealed(&std::fs::read(kept).unwrap()));
    assert_eq!(
        sealed::read(kept).unwrap(),
        bytes,
        "byte for byte, inside the seal"
    );
    assert_eq!(photo.content_hash, h);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn photos_begun_and_never_finished_are_swept() {
    let hub = hub(false).await;
    let phone = phone().await;
    let link = phone.pair(&hub.invite(), "Pixel", "").await.unwrap();
    let bytes = big_bytes();
    let h = hash(&bytes);
    let _ = phone
        .put(
            &link,
            &h,
            bytes.len() as u64,
            "a.jpg",
            &mut Breaks {
                inner: Cursor::new(bytes.clone()),
                limit: CHUNK,
            },
            0,
            &mut |_| {},
        )
        .await;
    assert_eq!(
        hub.desk.sweep(Duration::from_secs(3600)).unwrap(),
        0,
        "not stale yet"
    );
    assert_eq!(hub.desk.sweep(Duration::ZERO).unwrap(), 1);
    assert_eq!(phone.have(&link, &[h]).await.unwrap(), vec![Have::No]);
}
