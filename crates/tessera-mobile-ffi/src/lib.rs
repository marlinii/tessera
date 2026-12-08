//! The Tessera phone app's core (spec §5.3): what the Kotlin shell — and,
//! later, a Swift one — calls through UniFFI.
//!
//! The app is a thin shell. It finds the photos (Android's MediaStore),
//! opens them when asked, asks the system to run a sync on charge and Wi-Fi,
//! and shows what happened. Everything else is here, in Rust, shared with
//! the library:
//!
//! - **The phone's key**, made on first start and kept in the app's private
//!   storage: the phone's identity to its library, as a hub's key is to its
//!   peers.
//! - **The library it is paired with**, from the invite scanned off the
//!   library's Phones screen ([`read_qr`] reads the QR code from a camera
//!   frame, here).
//! - **A hash of every photo**, BLAKE3 like the library's, made once and
//!   remembered against the photo's size and date, so a photo is read again
//!   only when it changed.
//! - **Sending what the library lacks**, newest first, resumably, and
//!   remembering what it took, so a library is asked about each photo once.
//!
//! Files cross from the app as file descriptors the app detached from
//! Android's `ParcelFileDescriptor`: the app needs no file paths, which a
//! modern Android does not give.

#![deny(unsafe_code)]
#![warn(missing_debug_implementations)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tessera_core::ContentHash;
use tessera_sync::{hash_reader, Have, HubLink, Network, PhoneLink, SyncError, NOT_PAIRED};

uniffi::setup_scaffolding!();

/// What went wrong, as the app shows it.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum CompanionError {
    /// No library yet, or the library unpaired this phone.
    #[error("this phone is not paired with a library")]
    NotPaired,
    /// The library said no; the words are its own.
    #[error("{message}")]
    Refused {
        /// Why.
        message: String,
    },
    /// The library could not be reached: away from it with no road there,
    /// or it is not running. Tried again later.
    #[error("{message}")]
    Offline {
        /// What the network said.
        message: String,
    },
    /// Something that should have been one thing was another: an invite
    /// that is not one, a damaged answer.
    #[error("{message}")]
    Invalid {
        /// What.
        message: String,
    },
    /// The phone's own storage failed.
    #[error("{message}")]
    Storage {
        /// What.
        message: String,
    },
    /// A sync is already running.
    #[error("a sync is already running")]
    Busy,
}

impl From<SyncError> for CompanionError {
    fn from(e: SyncError) -> Self {
        match e {
            SyncError::Refused(m) if m == NOT_PAIRED => CompanionError::NotPaired,
            SyncError::Refused(message) => CompanionError::Refused { message },
            SyncError::Transport(message) => CompanionError::Offline { message },
            SyncError::Invalid(message) => CompanionError::Invalid { message },
            other => CompanionError::Storage {
                message: other.to_string(),
            },
        }
    }
}

impl From<std::io::Error> for CompanionError {
    fn from(e: std::io::Error) -> Self {
        CompanionError::Storage {
            message: e.to_string(),
        }
    }
}

/// The library this phone sends to.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LibraryInfo {
    /// What it calls itself.
    pub name: String,
    /// Its key, hex.
    pub id: String,
}

/// One photo on the phone, as the app found it.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LocalPhoto {
    /// The app's own handle for it (a MediaStore id): what [`PhotoSource`]
    /// is asked to open.
    pub key: String,
    /// Its file name, for the library to keep it under.
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
    /// When it last changed, in milliseconds since 1970.
    pub modified: i64,
    /// When it was taken, in milliseconds since 1970, or 0 when not known.
    pub taken: i64,
}

/// What a sync did.
#[derive(Clone, Debug, Default, PartialEq, uniffi::Record)]
pub struct SyncReport {
    /// Photos the app listed.
    pub looked_at: u64,
    /// Of them, read and hashed this time (new or changed).
    pub hashed: u64,
    /// The library had already.
    pub already_there: u64,
    /// Sent now.
    pub sent: u64,
    /// Their size.
    pub sent_bytes: u64,
    /// Could not be opened, or were refused.
    pub failed: u64,
    /// Waiting to be sent, when the sync stopped early.
    pub left: u64,
    /// Whether it stopped before the end: asked to, or the library went
    /// out of reach.
    pub stopped: bool,
    /// What to tell the owner, if anything.
    pub message: Option<String>,
}

/// How the app opens a photo for reading.
#[uniffi::export(with_foreign)]
pub trait PhotoSource: Send + Sync {
    /// A file descriptor for the photo `key`, detached for the core to read
    /// and close (`ParcelFileDescriptor.detachFd()`), or -1 when it cannot
    /// be opened — deleted since it was listed, say.
    fn open(&self, key: String) -> i32;
}

/// How the app hears how a sync is going.
#[uniffi::export(with_foreign)]
pub trait Progress: Send + Sync {
    /// `phase` is "looking" (hashing new photos) or "sending"; `done` of
    /// `total` in that phase; `current` the photo's name.
    fn on_progress(&self, phase: String, done: u64, total: u64, current: String);
}

/// What the phone remembers of each photo, and of what each library has.
#[derive(Default, Serialize, Deserialize)]
struct Memory {
    /// By the app's key: size, date and hash.
    photos: HashMap<String, Known>,
    /// By library id: hashes it is known to have.
    taken: HashMap<String, HashSet<String>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Known {
    size: u64,
    modified: i64,
    hash: String,
}

/// The phone's side, held by the app for as long as it runs.
#[derive(uniffi::Object)]
pub struct Companion {
    dir: PathBuf,
    name: Mutex<String>,
    model: String,
    network: Network,
    key: iroh::SecretKey,
    link: tokio::sync::OnceCell<PhoneLink>,
    library: Mutex<Option<HubLink>>,
    memory: Mutex<Memory>,
    stop: AtomicBool,
    running: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for Companion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Companion")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Write `bytes` to `path` whole or not at all.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let partial = path.with_extension("partial");
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, path)
}

fn info(hub: &HubLink) -> LibraryInfo {
    LibraryInfo {
        name: hub.name.clone(),
        id: hub.id.clone(),
    }
}

/// A file the app opened for us.
#[cfg(unix)]
fn adopt(fd: i32) -> std::io::Result<std::fs::File> {
    use std::os::fd::FromRawFd;
    if fd < 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "the photo could not be opened",
        ));
    }
    // SAFETY: the app hands over a descriptor it detached for us
    // (`ParcelFileDescriptor.detachFd()`, or `into_raw_fd` in tests): it is
    // open, and ours alone to read and close — which dropping the File does.
    #[allow(unsafe_code)]
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}

#[cfg(not(unix))]
fn adopt(_fd: i32) -> std::io::Result<std::fs::File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "file descriptors are a phone's",
    ))
}

impl Companion {
    /// [`Companion::new`] on a network of the caller's choosing — the
    /// loopback one, in tests.
    pub fn open_on(
        data_dir: &Path,
        phone_name: &str,
        model: &str,
        network: Network,
    ) -> Result<Arc<Self>, CompanionError> {
        std::fs::create_dir_all(data_dir)?;
        let key = tessera_relay::load_or_create_key(&data_dir.join("phone.key"))?;
        let library = match std::fs::read(data_dir.join("library.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let memory = match std::fs::read(data_dir.join("photos.json")) {
            // A memory that does not read is only a cost: photos are hashed
            // again, and the library asked again.
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Memory::default(),
            Err(e) => return Err(e.into()),
        };
        Ok(Arc::new(Companion {
            dir: data_dir.to_path_buf(),
            name: Mutex::new(phone_name.to_string()),
            model: model.to_string(),
            network,
            key,
            link: tokio::sync::OnceCell::new(),
            library: Mutex::new(library),
            memory: Mutex::new(memory),
            stop: AtomicBool::new(false),
            running: tokio::sync::Mutex::new(()),
        }))
    }

    async fn link(&self) -> Result<&PhoneLink, CompanionError> {
        self.link
            .get_or_try_init(|| PhoneLink::start(self.key.clone(), self.network))
            .await
            .map_err(CompanionError::from)
    }

    fn keep_library(&self, hub: Option<&HubLink>) -> Result<(), CompanionError> {
        let path = self.dir.join("library.json");
        match hub {
            Some(hub) => {
                let bytes =
                    serde_json::to_vec_pretty(hub).map_err(|e| CompanionError::Storage {
                        message: e.to_string(),
                    })?;
                write_whole(&path, &bytes)?;
            }
            None => match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            },
        }
        *lock(&self.library) = hub.cloned();
        Ok(())
    }

    fn keep_memory(&self) -> Result<(), CompanionError> {
        let bytes =
            serde_json::to_vec(&*lock(&self.memory)).map_err(|e| CompanionError::Storage {
                message: e.to_string(),
            })?;
        write_whole(&self.dir.join("photos.json"), &bytes)?;
        Ok(())
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// The hash of `photo`: remembered, or read now.
    async fn hash_of(
        &self,
        photo: &LocalPhoto,
        source: &Arc<dyn PhotoSource>,
    ) -> Result<(ContentHash, u64, bool), CompanionError> {
        let known = lock(&self.memory)
            .photos
            .get(&photo.key)
            .filter(|k| k.size == photo.size && k.modified == photo.modified)
            .cloned();
        if let Some(known) = known {
            if let Ok(hash) = ContentHash::from_hex(&known.hash) {
                return Ok((hash, known.size, false));
            }
        }
        let fd = source.open(photo.key.clone());
        let (hash, size) = tokio::task::spawn_blocking(move || hash_reader(adopt(fd)?))
            .await
            .map_err(|e| CompanionError::Storage {
                message: e.to_string(),
            })??;
        lock(&self.memory).photos.insert(
            photo.key.clone(),
            Known {
                // The size listed, with the date listed, is what is checked
                // next time; the size read is what is sent.
                size: photo.size,
                modified: photo.modified,
                hash: hash.to_hex(),
            },
        );
        Ok((hash, size, true))
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Companion {
    /// The phone's core, keeping what it knows in `data_dir` (the app's
    /// private storage), as a phone called `phone_name`.
    #[uniffi::constructor]
    pub fn new(
        data_dir: String,
        phone_name: String,
        model: String,
    ) -> Result<Arc<Self>, CompanionError> {
        Companion::open_on(Path::new(&data_dir), &phone_name, &model, Network::Internet)
    }

    /// This phone's key, hex: how its library knows it.
    pub fn id(&self) -> String {
        self.key.public().to_string()
    }

    /// The library this phone is paired with, if any.
    pub fn library(&self) -> Option<LibraryInfo> {
        lock(&self.library).as_ref().map(info)
    }

    /// What the phone calls itself, from now on.
    pub fn set_name(&self, name: String) {
        *lock(&self.name) = name;
    }

    /// Pair with the library whose invite this is (the QR code's text).
    pub async fn pair(&self, invite: String) -> Result<LibraryInfo, CompanionError> {
        let name = lock(&self.name).clone();
        let hub = self
            .link()
            .await?
            .pair(invite.trim(), &name, &self.model)
            .await?;
        self.keep_library(Some(&hub))?;
        Ok(info(&hub))
    }

    /// Forget the library, here. It still lists this phone until it is
    /// unpaired there.
    pub fn forget_library(&self) -> Result<(), CompanionError> {
        self.keep_library(None)
    }

    /// Say hello to the library: its name, or why it cannot be reached.
    pub async fn check(&self) -> Result<LibraryInfo, CompanionError> {
        let hub = lock(&self.library)
            .clone()
            .ok_or(CompanionError::NotPaired)?;
        let link = self.link().await?;
        link.know(&hub);
        let name = lock(&self.name).clone();
        match link.hello(&hub, &name, &self.model).await {
            Ok(said) => {
                if said != hub.name {
                    self.keep_library(Some(&HubLink {
                        name: said,
                        ..hub.clone()
                    }))?;
                }
                Ok(self.library().unwrap_or_else(|| info(&hub)))
            }
            Err(e) => {
                let e = CompanionError::from(e);
                if matches!(e, CompanionError::NotPaired) {
                    self.keep_library(None)?;
                }
                Err(e)
            }
        }
    }

    /// Stop the sync that is running, after the photo it is sending.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Send the library what it lacks of `photos`, newest first: read and
    /// hash the ones not seen before, ask the library about the ones it is
    /// not known to have, send those.
    pub async fn sync(
        &self,
        photos: Vec<LocalPhoto>,
        source: Arc<dyn PhotoSource>,
        progress: Arc<dyn Progress>,
    ) -> Result<SyncReport, CompanionError> {
        let _one = self.running.try_lock().map_err(|_| CompanionError::Busy)?;
        self.stop.store(false, Ordering::SeqCst);
        let hub = self
            .check()
            .await
            .and_then(|_| lock(&self.library).clone().ok_or(CompanionError::NotPaired))?;
        let link = self.link().await?;

        let mut photos = photos;
        photos.sort_by_key(|p| std::cmp::Reverse(if p.taken > 0 { p.taken } else { p.modified }));
        let mut report = SyncReport {
            looked_at: photos.len() as u64,
            ..SyncReport::default()
        };

        // 1. A hash for every photo: remembered, or read now.
        let total = photos.len() as u64;
        let mut hashed = Vec::with_capacity(photos.len());
        for (i, photo) in photos.iter().enumerate() {
            if self.stopped() {
                report.stopped = true;
                break;
            }
            match self.hash_of(photo, &source).await {
                Ok((hash, size, read)) => {
                    if read {
                        report.hashed += 1;
                        progress.on_progress(
                            "looking".into(),
                            i as u64 + 1,
                            total,
                            photo.name.clone(),
                        );
                        if report.hashed.is_multiple_of(200) {
                            self.keep_memory()?;
                        }
                    }
                    hashed.push((photo, hash, size));
                }
                Err(_) => report.failed += 1,
            }
        }
        self.keep_memory()?;

        // 2. Ask about the ones the library is not known to have.
        let read = hashed.len() as u64;
        let asking: Vec<_> = {
            let memory = lock(&self.memory);
            let taken = memory.taken.get(&hub.id);
            hashed
                .into_iter()
                .filter(|(_, h, _)| !taken.is_some_and(|t| t.contains(&h.to_hex())))
                .collect()
        };
        report.already_there = read - asking.len() as u64;
        if report.stopped {
            report.left = asking.len() as u64;
            return Ok(report);
        }
        let hashes: Vec<ContentHash> = asking.iter().map(|(_, h, _)| *h).collect();
        let answers = link
            .have(&hub, &hashes)
            .await
            .map_err(CompanionError::from)?;
        let mut sending = Vec::new();
        {
            let mut memory = lock(&self.memory);
            let taken = memory.taken.entry(hub.id.clone()).or_default();
            for ((photo, hash, size), have) in asking.into_iter().zip(answers) {
                match have {
                    Have::Yes => {
                        taken.insert(hash.to_hex());
                        report.already_there += 1;
                    }
                    Have::No => sending.push((photo, hash, size, 0)),
                    Have::From(n) => sending.push((photo, hash, size, n)),
                }
            }
        }
        self.keep_memory()?;

        // 3. Send what it lacks.
        let total = sending.len() as u64;
        for (i, (photo, hash, size, from)) in sending.iter().enumerate() {
            if self.stopped() {
                report.stopped = true;
                report.left = total - i as u64;
                break;
            }
            progress.on_progress("sending".into(), i as u64, total, photo.name.clone());
            let file = match adopt(source.open(photo.key.clone())) {
                Ok(file) => file,
                Err(_) => {
                    report.failed += 1;
                    continue;
                }
            };
            let mut file = file;
            let mut ignore = |_: u64| {};
            match link
                .put(
                    &hub,
                    hash,
                    *size,
                    &photo.name,
                    &mut file,
                    *from,
                    &mut ignore,
                )
                .await
            {
                Ok(_) => {
                    report.sent += 1;
                    report.sent_bytes += size;
                    lock(&self.memory)
                        .taken
                        .entry(hub.id.clone())
                        .or_default()
                        .insert(hash.to_hex());
                    if report.sent.is_multiple_of(20) {
                        self.keep_memory()?;
                    }
                }
                Err(SyncError::Refused(m)) if m == NOT_PAIRED => {
                    self.keep_memory()?;
                    self.keep_library(None)?;
                    return Err(CompanionError::NotPaired);
                }
                // Out of reach: the rest waits for the next sync.
                Err(SyncError::Transport(m)) => {
                    report.stopped = true;
                    report.left = total - i as u64;
                    report.message = Some(format!("{} went out of reach: {m}", hub.name));
                    break;
                }
                Err(e) => {
                    report.failed += 1;
                    report.message = Some(format!("{}: {e}", photo.name));
                }
            }
        }
        progress.on_progress("sending".into(), report.sent, total, String::new());
        self.keep_memory()?;
        Ok(report)
    }
}

/// The text of a QR code in a camera frame: `luma` is the frame's
/// brightness, one byte a pixel, `width` × `height`, row by row (the Y plane
/// a camera gives). `None` when there is no code in it that reads.
#[uniffi::export]
pub fn read_qr(luma: Vec<u8>, width: u32, height: u32) -> Option<String> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || luma.len() < w * h {
        return None;
    }
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| luma[y * w + x]);
    image
        .detect_grids()
        .into_iter()
        .find_map(|grid| grid.decode().ok().map(|(_, text)| text))
}

/// Whether `text` is an invite for a phone — what to say when the owner
/// scans a peer's invite, or anything else, by mistake.
#[uniffi::export]
pub fn is_phone_invite(text: String) -> bool {
    tessera_sync::PhoneInvite::decode(&text).is_ok()
}
