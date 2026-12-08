//! The phone app's core against a real library on this machine: paired by
//! invite, photos handed over as file descriptors the way Android hands
//! them, only what is new sent, and what was hashed remembered across a
//! restart.

use std::collections::HashMap;
use std::os::fd::IntoRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iroh::protocol::Router;
use tessera_core::{Phone, PhoneStore, PhotoStore};
use tessera_index::{Indexer, Outcome};
use tessera_mobile::{
    is_phone_invite, read_qr, LocalPhoto, PhoneCore, PhoneError, PhotoSource, Progress,
};
use tessera_store::SqliteStore;
use tessera_sync::{Desk, Intake, Network, Taken, ALPN};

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
    _dir: tempfile::TempDir,
}

async fn hub() -> Hub {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("library.db")).unwrap());
    let desk = Desk::new(
        store.clone(),
        Library(store.clone()),
        dir.path().join("phones"),
        "Home library",
    );
    let endpoint = tessera_relay::bind(iroh::SecretKey::generate(), Network::Loopback)
        .await
        .unwrap();
    let router = Router::builder(endpoint)
        .accept(ALPN, desk.handler())
        .spawn();
    Hub {
        store,
        desk,
        router,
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

/// The phone's gallery: files in a folder, opened as Android opens them —
/// a descriptor handed over for the core to read and close.
struct Gallery {
    dir: PathBuf,
    opened: Mutex<HashMap<String, u32>>,
}

impl Gallery {
    fn new(dir: &Path) -> Arc<Self> {
        std::fs::create_dir_all(dir).unwrap();
        Arc::new(Gallery {
            dir: dir.to_path_buf(),
            opened: Mutex::new(HashMap::new()),
        })
    }

    fn take(&self, name: &str, shade: u8, when: i64) -> LocalPhoto {
        let path = self.dir.join(name);
        image::RgbImage::from_fn(40, 30, |x, y| image::Rgb([shade, x as u8 * 4, y as u8 * 6]))
            .save(&path)
            .unwrap();
        LocalPhoto {
            key: name.to_string(),
            name: name.to_string(),
            size: std::fs::metadata(&path).unwrap().len(),
            modified: when,
            taken: when,
        }
    }

    fn opened(&self, key: &str) -> u32 {
        self.opened.lock().unwrap().get(key).copied().unwrap_or(0)
    }
}

impl PhotoSource for Gallery {
    fn open(&self, key: String) -> i32 {
        *self.opened.lock().unwrap().entry(key.clone()).or_default() += 1;
        match std::fs::File::open(self.dir.join(&key)) {
            Ok(f) => f.into_raw_fd(),
            Err(_) => -1,
        }
    }
}

#[derive(Default)]
struct Heard(Mutex<Vec<(String, u64, u64)>>);

impl Progress for Heard {
    fn on_progress(&self, phase: String, done: u64, total: u64, _current: String) {
        self.0.lock().unwrap().push((phase, done, total));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_sends_what_is_new_and_remembers_what_it_read() {
    let hub = hub().await;
    let phone_dir = tempfile::tempdir().unwrap();
    let data = phone_dir.path().join("app");
    let gallery = Gallery::new(&phone_dir.path().join("DCIM"));

    let companion =
        PhoneCore::open_on(&data, "Pixel 9", "Google Pixel 9", Network::Loopback).unwrap();
    assert!(companion.library().is_none());
    let err = companion.check().await.unwrap_err();
    assert!(matches!(err, PhoneError::NotPaired));

    let invite = hub.invite();
    assert!(is_phone_invite(invite.clone()));
    assert!(!is_phone_invite("TESSERA1ABC".into()));
    let library = companion.pair(invite).await.unwrap();
    assert_eq!(library.name, "Home library");
    assert_eq!(companion.library(), Some(library.clone()));
    assert_eq!(hub.store.phones().unwrap()[0].endpoint, companion.id());

    let mut photos = vec![
        gallery.take("PXL_1.png", 10, 1_000),
        gallery.take("PXL_2.png", 20, 3_000),
        gallery.take("PXL_3.png", 30, 2_000),
    ];
    let heard = Arc::new(Heard::default());
    let report = companion
        .sync(photos.clone(), gallery.clone(), heard.clone())
        .await
        .unwrap();
    assert_eq!(
        (
            report.looked_at,
            report.hashed,
            report.already_there,
            report.sent,
            report.failed
        ),
        (3, 3, 0, 3, 0),
        "{report:?}"
    );
    assert!(!report.stopped);
    assert_eq!(hub.store.count().unwrap(), 3);
    let said = heard.0.lock().unwrap().clone();
    assert!(said.iter().any(|(phase, _, _)| phase == "looking"));
    assert_eq!(said.last(), Some(&("sending".to_string(), 3, 3)));

    // Started again — the app was killed — it reads nothing twice and asks
    // the library about nothing it already took.
    drop(companion);
    let companion = PhoneCore::open_on(&data, "Pixel 9", "", Network::Loopback).unwrap();
    assert_eq!(companion.library(), Some(library));
    photos.push(gallery.take("PXL_4.png", 40, 4_000));
    let report = companion
        .sync(photos.clone(), gallery.clone(), heard.clone())
        .await
        .unwrap();
    assert_eq!(
        (report.hashed, report.already_there, report.sent),
        (1, 3, 1),
        "{report:?}"
    );
    assert_eq!(gallery.opened("PXL_1.png"), 2, "hashed once, sent once");
    assert_eq!(gallery.opened("PXL_4.png"), 2);
    assert_eq!(hub.store.count().unwrap(), 4);

    // A photo deleted since it was listed is counted, not fatal.
    photos.push(LocalPhoto {
        key: "gone.png".into(),
        name: "gone.png".into(),
        size: 10,
        modified: 5_000,
        taken: 5_000,
    });
    let report = companion
        .sync(photos.clone(), gallery.clone(), heard.clone())
        .await
        .unwrap();
    assert_eq!((report.failed, report.sent), (1, 0), "{report:?}");

    // Unpaired at the library: the phone hears it, and forgets the library.
    let id = hub.store.phones().unwrap()[0].id;
    hub.store.unpair_phone(id).unwrap();
    let err = companion
        .sync(photos, gallery.clone(), heard)
        .await
        .unwrap_err();
    assert!(matches!(err, PhoneError::NotPaired), "{err:?}");
    assert!(companion.library().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_sync_says_what_is_left() {
    let hub = hub().await;
    let phone_dir = tempfile::tempdir().unwrap();
    let gallery = Gallery::new(&phone_dir.path().join("DCIM"));
    let companion = PhoneCore::open_on(
        &phone_dir.path().join("app"),
        "Pixel",
        "",
        Network::Loopback,
    )
    .unwrap();
    companion.pair(hub.invite()).await.unwrap();
    let photos = vec![gallery.take("a.png", 1, 1), gallery.take("b.png", 2, 2)];

    /// Stops the sync as soon as the first photo is being sent.
    struct StopAtFirst(Arc<PhoneCore>);
    impl Progress for StopAtFirst {
        fn on_progress(&self, phase: String, _done: u64, _total: u64, current: String) {
            if phase == "sending" && !current.is_empty() {
                self.0.stop();
            }
        }
    }
    let report = companion
        .sync(
            photos.clone(),
            gallery.clone(),
            Arc::new(StopAtFirst(companion.clone())),
        )
        .await
        .unwrap();
    assert!(report.stopped, "{report:?}");
    assert_eq!(
        (report.sent, report.left),
        (1, 1),
        "the photo under way is finished"
    );

    let report = companion
        .sync(photos, gallery, Arc::new(Heard::default()))
        .await
        .unwrap();
    assert_eq!((report.sent, report.already_there), (1, 1), "{report:?}");
}

/// A QR code as a phone's camera hands it over: the brightness of a whole
/// 1280×960 frame, the code turned a quarter (the sensor lies sideways),
/// in greys rather than black and white, on a textured background.
fn camera_frame(text: &str) -> (Vec<u8>, u32, u32) {
    let code = qrcode::QrCode::new(text.as_bytes()).unwrap();
    let modules = code.width();
    let colors = code.to_colors();
    let (w, h) = (1280usize, 960usize);
    let (scale, quiet) = (6, 4);
    let side = (modules + 2 * quiet) * scale;
    let (left, top) = ((w - side) / 2 + 37, (h - side) / 2 - 21);
    // Wood grain, give or take.
    let mut luma: Vec<u8> = (0..w * h)
        .map(|i| (90 + (i % w * 7 + i / w * 13) % 50) as u8)
        .collect();
    for v in 0..side {
        for u in 0..side {
            // Turned a quarter: the code's column u is the frame's row.
            let (mx, my) = (u / scale, v / scale);
            let dark = mx >= quiet
                && my >= quiet
                && mx < modules + quiet
                && my < modules + quiet
                && colors[(my - quiet) * modules + (mx - quiet)] == qrcode::Color::Dark;
            luma[(top + u) * w + left + (side - 1 - v)] = if dark { 45 } else { 205 };
        }
    }
    (luma, w as u32, h as u32)
}

#[tokio::test]
async fn the_pairing_code_is_read_from_a_camera_frame() {
    let hub = hub().await;
    let invite = hub.invite();
    let (luma, w, h) = camera_frame(&invite);
    assert_eq!(read_qr(luma, w, h), Some(invite));
    assert_eq!(read_qr(vec![255; 100 * 100], 100, 100), None);
    assert_eq!(
        read_qr(vec![0; 10], 100, 100),
        None,
        "a frame too short is no frame"
    );
}
